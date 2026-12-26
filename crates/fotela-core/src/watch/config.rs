//! Which folders are watched, for which library (`watch.json`). Brief 03.

use crate::instance::{Located, Resolved};
use crate::watch::WatchFolder;
use crate::{Error, Instance, Result};
use fotela_store::DocScope;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const WATCH: &str = "watch.json";
const WATCH_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct WatchDoc {
    v: u32,
    folders: Vec<WatchFolder>,
}

/// A folder as a person named it, and what it is on the disk now. Looked at
/// apart from the instance, so that a server does it off its writer thread:
/// a folder on a share that hangs holds up the request, not every write.
#[derive(Debug, Clone)]
pub struct Named {
    asked: PathBuf,
    found: Option<Located>,
}

impl Named {
    /// `dir`, and the folder it leads to now, if any.
    pub fn look(dir: &Path) -> Named {
        Named {
            asked: dir.to_owned(),
            found: Located::find(dir),
        }
    }

    /// `dir`, looked at only when it is not the name of one of `watched`:
    /// a watched folder on a share that hangs is still found by the name
    /// recorded.
    pub fn among(dir: &Path, watched: &[WatchFolder]) -> Named {
        let recorded = dir.to_str().is_some_and(|d| watched.iter().any(|f| f.dir == d));
        Named {
            asked: dir.to_owned(),
            found: if recorded { None } else { Located::find(dir) },
        }
    }
}

impl Resolved {
    /// The folders of the external libraries among `libraries` and the
    /// watched folders `watched`: what a watched folder or an external
    /// library must not overlap.
    pub fn around(libraries: &[fotela_protocol::LibraryDoc], watched: &[WatchFolder]) -> Resolved {
        let roots = libraries.iter().filter_map(|l| l.external_root.as_deref());
        Resolved::of(roots.chain(watched.iter().map(|f| f.dir.as_str())))
    }
}

/// Where `dir` is among `folders`: by the name recorded, or else by where it
/// led when the caller looked. Nothing is looked at here.
fn position(folders: &[WatchFolder], dir: &Named) -> Result<usize> {
    let recorded = |d: &str| folders.iter().position(|f| f.dir == d);
    (dir.asked.to_str())
        .and_then(recorded)
        .or_else(|| recorded(dir.found.as_ref()?.path().to_str()?))
        .ok_or_else(|| Error::Rejected(format!("{} is not a watched folder", dir.asked.display())))
}

impl Instance {
    /// The watched folders, sorted by `dir`. Works on a read-only instance.
    ///
    /// An encrypted data directory has none, and its store no place to record one.
    pub fn watch_folders(&self) -> Result<Vec<WatchFolder>> {
        if self.needs_plain("a watched folder").is_err() {
            return Ok(Vec::new());
        }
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
    /// `dir` was looked at by the caller, and `around` holds the folders of
    /// the external libraries and the watched folders as the caller found
    /// them ([`Resolved::around`]); `dir` may overlap none of them, as
    /// recorded or as found, nor the data directory. Nothing is looked at
    /// here, so a share that hangs does not hold up the writer.
    pub fn watch_add(&self, dir: &Named, slug: &str, delete_after_import: bool, around: &Resolved) -> Result<WatchFolder> {
        self.writable()?;
        self.needs_plain("a watched folder, whose photos lie in it in the clear")?;
        let lib = self.library(slug)?.clone();
        if !self.blobs().capabilities(&lib.library_id).writable {
            return Err(Error::Rejected(format!(
                "library {slug} is an external library: a watched folder cannot import into it"
            )));
        }
        let shown = dir.asked.display();
        let Some(found) = &dir.found else {
            return Err(Error::Rejected(format!("{shown}: not a folder that can be read")));
        };
        let Some(text) = found.path().to_str() else {
            return Err(Error::Rejected(format!("{shown}: the folder's path is not valid UTF-8")));
        };
        let mut folders = self.watch_folders()?;
        if folders.iter().any(|other| other.dir == text) {
            return Err(Error::Rejected(format!("{shown} is already watched")));
        }
        self.refuse_overlap(&shown.to_string(), found, &folders, around)?;
        let folder = WatchFolder {
            dir: text.to_owned(),
            library_id: lib.library_id.clone(),
            delete_after_import,
        };
        folders.push(folder.clone());
        self.write_watch_folders(folders)?;
        Ok(folder)
    }

    /// Stop watching `dir` ([`Named::among`]). Returns what was removed.
    /// Assets imported from it stay.
    pub fn watch_remove(&self, dir: &Named) -> Result<WatchFolder> {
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
    ///
    /// Turning it on is refused, as `watch_add` refuses, when the folder
    /// overlaps the data directory, an external library's folder or another
    /// watched folder: as recorded, as `dir` was found ([`Named::look`]) and
    /// as `around` holds them ([`Resolved::around`]). A path may have become a
    /// link, or a library been created, since the folder was added. Turning
    /// it off is never refused, and `around` is not read.
    pub fn watch_change(&self, dir: &Named, delete_after_import: bool, around: &Resolved) -> Result<WatchFolder> {
        self.writable()?;
        let mut folders = self.watch_folders()?;
        let at = position(&folders, dir)?;
        if delete_after_import {
            let recorded = folders[at].dir.clone();
            let others: Vec<WatchFolder> = (folders.iter().enumerate())
                .filter(|(n, _)| *n != at)
                .map(|(_, f)| f.clone())
                .collect();
            let as_recorded = Located::recorded(Path::new(&recorded));
            for found in std::iter::once(&as_recorded).chain(&dir.found) {
                self.refuse_overlap(&recorded, found, &others, around)?;
            }
        }
        folders[at].delete_after_import = delete_after_import;
        let folder = folders[at].clone();
        self.write_watch_folders(folders)?;
        Ok(folder)
    }

    /// Refused when the folder `dir`, said as `shown`, overlaps the data
    /// directory, an external library's folder or one of `others`, each as
    /// recorded or as `around` found it.
    fn refuse_overlap(&self, shown: &str, dir: &Located, others: &[WatchFolder], around: &Resolved) -> Result<()> {
        if dir.overlaps(&self.data_dir) {
            return Err(Error::Rejected(
                "the watched folder and the data directory must not contain one another".into(),
            ));
        }
        for other in self.libraries() {
            let Some(root) = &other.external_root else { continue };
            if around.overlaps(dir, root) {
                return Err(Error::Rejected(format!(
                    "{shown} overlaps the folder of the external library {}",
                    other.slug
                )));
            }
        }
        for other in others {
            if around.overlaps(dir, &other.dir) {
                return Err(Error::Rejected(format!("{shown} overlaps the watched folder {}", other.dir)));
            }
        }
        Ok(())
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
