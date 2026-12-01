//! `repair --adopt-orphans` (design doc §6.4).
//!
//! An orphan is a complete original with no sidecar: what an import leaves if
//! it dies between renaming files into place and writing sidecars. Running
//! that import again is the better fix, because it still knows the original
//! file names and which files belong together. Adoption is for when the
//! source is gone. It is never automatic: a file whose purge was interrupted
//! must not come back to life.

use crate::{Error, Instance, Result};
use fotela_index as index;
use fotela_media::Sniff;
use fotela_protocol::sidecar::{SIDECAR_VERSION, role};
use fotela_protocol::{AssetId, BlobEntry, ContentHash, EXTRACTOR_VERSION, Locator, Sidecar, SidecarFile, Source};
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
                let mut leave = |why: &str| report.left.push((shown.clone(), why.to_owned()));
                let mut reader = self.blobs().open(id, &locator)?;
                let mut hasher = blake3::Hasher::new();
                let mut size = 0u64;
                let mut buf = vec![0u8; 1 << 16];
                loop {
                    let n = reader
                        .read(&mut buf)
                        .map_err(|e| crate::Error::Damaged(format!("{shown}: {e}")))?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    size += n as u64;
                }
                let hash = ContentHash::from_bytes(hasher.finalize().as_bytes());
                if index::is_purged(conn, id, &hash)? {
                    leave("this content was purged; delete the file by hand if it should be gone");
                    continue;
                }
                if let Some(row) = index::find_blob(conn, id, &hash)? {
                    leave(&format!("the library already has this content at {}", row.locator));
                    continue;
                }
                reader
                    .seek(SeekFrom::Start(0))
                    .map_err(|e| crate::Error::Damaged(format!("{shown}: {e}")))?;
                let kind = match fotela_media::sniff(&mut reader) {
                    Ok(Sniff::Supported(kind)) => kind,
                    _ => {
                        leave("not a photo or video this version can import");
                        continue;
                    }
                };
                let exif = fotela_media::extract(&mut reader, &kind);
                let now = self.env.clock.now();
                let asset_id = AssetId::from_u128(self.env.new_id());
                let key = self.meta().sidecar_key(&locator, &asset_id);
                if self.meta().get_sidecar(id, &key)?.is_some() {
                    leave("a sidecar already exists at its place; run `fotela rebuild`");
                    continue;
                }
                let sidecar = Sidecar {
                    v: SIDECAR_VERSION,
                    asset_id,
                    imported_at: now,
                    extractor: EXTRACTOR_VERSION,
                    blobs: vec![BlobEntry {
                        role: role::PRIMARY.to_owned(),
                        content_hash: hash,
                        size,
                        mime: kind.mime.to_owned(),
                        locator: locator.clone(),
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
                report.adopted.push(shown);
            }
        }
        Ok(report)
    }
}
