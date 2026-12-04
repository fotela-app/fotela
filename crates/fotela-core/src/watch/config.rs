//! Which folders are watched, for which library (`watch.json`). Brief 03.

use crate::instance::{Resolved, overlaps};
use crate::watch::WatchFolder;
use crate::{Error, Instance, Result, io_err};
use fotela_store::DocScope;
use serde::{Deserialize, Serialize};
use std::path::Path;

const WATCH: &str = "watch.json";
const WATCH_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct WatchDoc {
    v: u32,
    folders: Vec<WatchFolder>,
}

/// Where `dir` is among `folders`: by the name recorded, which touches no
/// disk (a folder on a share that hangs is removed all the same), or else by
/// where it leads.
fn position(folders: &[WatchFolder], dir: &Path) -> Result<usize> {
    let recorded = |d: &str| folders.iter().position(|f| f.dir == d);
    dir.to_str()
        .and_then(recorded)
        .or_else(|| {
            let canonical = std::fs::canonicalize(dir).ok()?;
            recorded(canonical.to_str()?)
        })
        .ok_or_else(|| Error::Rejected(format!("{} is not a watched folder", dir.display())))
}

impl Instance {
    /// The watched folders, sorted by `dir`. Works on a read-only instance.
    pub fn watch_folders(&self) -> Result<Vec<WatchFolder>> {
        let Some(bytes) = self.meta().get_doc(&DocScope::Instance, WATCH)? else {
            return Ok(Vec::new());
        };
        let damaged = |why: String| Error::Damaged(format!("{WATCH} cannot be read: {why}"));
        let doc: WatchDoc = serde_json::from_slice(&bytes).map_err(|e| damaged(e.to_string()))?;
        if doc.v != WATCH_VERSION {
            return Err(damaged(format!("version {} is not known", doc.v)));
        }
        let mut folders = doc.folders;
        folders.sort_by(|a, b| a.dir.cmp(&b.dir));
        Ok(folders)
    }

    /// Start watching `dir` for the library `slug`. Returns what was recorded.
    /// `roots`: the folders of the external libraries, resolved by the caller
    /// ([`Resolved::external_roots`]); `dir` may not overlap one, as recorded
    /// or where it leads now.
    pub fn watch_add(&self, dir: &Path, slug: &str, delete_after_import: bool, roots: &Resolved) -> Result<WatchFolder> {
        self.writable()?;
        let lib = self.library(slug)?.clone();
        if !self.blobs().capabilities(&lib.library_id).writable {
            return Err(Error::Rejected(format!(
                "library {slug} is an external library: a watched folder cannot import into it"
            )));
        }
        let shown = dir.display();
        let canonical = match std::fs::canonicalize(dir) {
            Ok(path) if path.is_dir() => path,
            _ => return Err(Error::Rejected(format!("{shown}: not a folder that can be read"))),
        };
        let Some(text) = canonical.to_str() else {
            return Err(Error::Rejected(format!("{shown}: the folder's path is not valid UTF-8")));
        };
        let data_dir = std::fs::canonicalize(&self.root).map_err(io_err(&self.root))?;
        if overlaps(&canonical, &data_dir) {
            return Err(Error::Rejected(
                "the watched folder and the data directory must not contain one another".into(),
            ));
        }
        // A library made after `roots` was resolved is compared as recorded:
        // nothing is resolved here, so a share that hangs does not hold up the writer.
        for other in self.libraries() {
            let Some(root) = &other.external_root else { continue };
            if roots.overlaps(&canonical, root) {
                return Err(Error::Rejected(format!(
                    "{shown} overlaps the folder of the external library {}",
                    other.slug
                )));
            }
        }
        let mut folders = self.watch_folders()?;
        for other in &folders {
            let other_path = Path::new(&other.dir);
            if other_path == canonical {
                return Err(Error::Rejected(format!("{shown} is already watched")));
            }
            if overlaps(&canonical, other_path) {
                return Err(Error::Rejected(format!("{shown} overlaps the watched folder {}", other.dir)));
            }
        }
        let folder = WatchFolder {
            dir: text.to_owned(),
            library_id: lib.library_id.clone(),
            delete_after_import,
        };
        folders.push(folder.clone());
        self.write_watch_folders(folders)?;
        Ok(folder)
    }

    /// Stop watching `dir`. Returns what was removed. Assets imported from it stay.
    pub fn watch_remove(&self, dir: &Path) -> Result<WatchFolder> {
        self.writable()?;
        let mut folders = self.watch_folders()?;
        let folder = folders.remove(position(&folders, dir)?);
        self.write_watch_folders(folders)?;
        self.index().tx(|conn| -> Result<()> {
            fotela_index::forget_watch_dir(conn, &folder.dir)?;
            Ok(())
        })?;
        Ok(folder)
    }

    /// Turn the delete switch of the watched folder `dir` on or off. Returns
    /// the folder as recorded now. What the index remembers of it stays: a
    /// file already dealt with is not read again, so turning the switch on
    /// removes only files dealt with from then on.
    pub fn watch_change(&self, dir: &Path, delete_after_import: bool) -> Result<WatchFolder> {
        self.writable()?;
        let mut folders = self.watch_folders()?;
        let at = position(&folders, dir)?;
        folders[at].delete_after_import = delete_after_import;
        let folder = folders[at].clone();
        self.write_watch_folders(folders)?;
        Ok(folder)
    }

    fn write_watch_folders(&self, mut folders: Vec<WatchFolder>) -> Result<()> {
        folders.sort_by(|a, b| a.dir.cmp(&b.dir));
        let doc = WatchDoc {
            v: WATCH_VERSION,
            folders,
        };
        let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|e| Error::Damaged(format!("{WATCH} cannot be written: {e}")))?;
        bytes.push(b'\n');
        self.meta().put_doc(&DocScope::Instance, WATCH, &bytes)?;
        self.watch_writes.set(self.watch_writes.get() + 1);
        Ok(())
    }

    /// How many times `watch.json` was written through this instance.
    pub(crate) fn watch_writes(&self) -> u64 {
        self.watch_writes.get()
    }
}
