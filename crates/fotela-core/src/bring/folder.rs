//! Which folder an export may be read from.

use crate::instance::{Instance, Located};
use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// What the folder of an export must keep clear of. Asked of the instance, and then used apart from
/// it: looking at a folder on a share that hangs must not hold a server's writer up.
pub struct ExportRules {
    own: Vec<(&'static str, PathBuf)>,
    /// The watched folders whose files are removed once they are imported.
    emptied: Vec<String>,
}

impl Instance {
    pub fn export_rules(&self) -> Result<ExportRules> {
        let mut own = vec![
            ("the data directory", self.root.clone()),
            ("the cache folder", self.cache_dir.clone()),
        ];
        if let Some(cache) = &self.env.storage.cache_root {
            own.push(("the cache folder", cache.clone()));
        }
        // A `watch.json` that cannot be read is this request's trouble and not the writer's.
        let watched = self.watch_folders().map_err(|e| Error::Rejected(e.to_string()))?;
        let emptied = watched.into_iter().filter(|w| w.delete_after_import).map(|w| w.dir);
        Ok(ExportRules {
            own,
            emptied: emptied.collect(),
        })
    }
}

impl ExportRules {
    /// The folder by the path it really has, or why nothing is imported from it. A watched folder
    /// that keeps its files and the folder of an external library may hold an export: it is only read.
    pub fn check(&self, dir: &Path) -> Result<PathBuf> {
        let shown = dir.display();
        let refused = |why: String| Err(Error::Rejected(format!("{shown} {why}")));
        let Some(found) = Located::find(dir) else {
            return refused("is not a folder that can be read".into());
        };
        if let Err(e) = std::fs::read_dir(found.path()) {
            return refused(format!("cannot be read: {e}"));
        }
        // What is not there now is compared by the path recorded for it.
        let there = |path: &Path| Located::find(path).unwrap_or_else(|| Located::recorded(path));
        for (what, path) in &self.own {
            if found.overlaps(&there(path)) {
                return refused(format!("and {what} must not contain one another"));
            }
        }
        for watched in &self.emptied {
            if found.overlaps(&there(Path::new(watched))) {
                return refused(format!(
                    "overlaps the watched folder {watched}, whose files are deleted after import: turn that off first"
                ));
            }
        }
        Ok(found.path().to_owned())
    }
}
