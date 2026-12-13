//! What the app remembers: the folder the person chose. Written once, by the
//! first window's Start, after that folder became a data directory.

use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// fotela's data directory.
    pub data_dir: PathBuf,
}

impl Settings {
    /// The settings in `dir`; `None` when there are none yet (the first run).
    pub fn load(dir: &Path) -> io::Result<Option<Settings>> {
        let path = dir.join(FILE);
        match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Save into `dir`, made if missing: written beside and renamed into place,
    /// so a crash leaves the old settings or the new, never half of one.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let temp = dir.join(format!("{FILE}.new"));
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(self).map_err(io::Error::other)?)?;
        file.sync_all()?;
        std::fs::rename(&temp, dir.join(FILE))
    }
}
