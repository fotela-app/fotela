//! `db/face-models/` in the cache folder: the face models an administrator had downloaded, each
//! under the name the face helper looks for, with its notice beside it. A cache: not truth, not
//! backed up; lost, a model is downloaded again. The same for everybody, so not sealed in an
//! encrypted data directory. The models that ship with fotela are not here.

use crate::fsutil::{atomic_write, create_dirs, io_err, remove_optional, sync_dir};
use crate::published::{self, InstallError, PublishedFile, PublishedSource};
use crate::{Result, StoreError};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// A model as fotela publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaceModelFile {
    /// The name the helper looks for.
    pub name: String,
    pub published: PublishedFile,
    /// Who made it and under which licence, kept beside it as `<name>.txt`.
    pub notice: String,
}

#[derive(Clone)]
pub struct FaceModelsFolder {
    dir: PathBuf,
    flush: bool,
}

impl FaceModelsFolder {
    /// The folder `<cache_dir>/db/face-models/`.
    pub fn in_cache(cache_dir: &Path, flush: bool) -> Self {
        Self {
            dir: cache_dir.join("db").join("face-models"),
            flush,
        }
    }

    /// The folder, for the face helper that reads the models and for nothing else. It may not be
    /// there.
    pub fn for_helper(&self) -> &Path {
        &self.dir
    }

    /// Bytes the model `name` takes on the disk; none when it is not installed.
    pub fn size(&self, name: &str) -> Result<Option<u64>> {
        let path = self.path_of(name)?;
        match fs::symlink_metadata(&path) {
            Ok(found) => Ok(found.is_file().then_some(found.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    /// Removes the model `name` and its notice; one that is not there is fine.
    pub fn remove(&self, name: &str) -> Result<()> {
        let removed = remove_optional(&self.path_of(name)?)?;
        let notice = remove_optional(&self.dir.join(notice_of(name)))?;
        if (removed || notice) && self.flush {
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    /// Removes what an interrupted download left. Asked once when the server starts.
    pub fn tidy(&self) -> Result<()> {
        published::tidy(&self.dir)
    }

    /// Downloads `model` from its address. `progress` is told the gzipped bytes read so far; false
    /// from it stops the download.
    pub fn install(
        &self,
        model: &FaceModelFile,
        source: &PublishedSource,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> std::result::Result<(), InstallError> {
        let mut body = source.open(&model.published)?;
        self.install_from(model, &mut body, progress)
    }

    /// As `install`, from bytes already at hand.
    pub fn install_from(
        &self,
        model: &FaceModelFile,
        from: &mut dyn Read,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> std::result::Result<(), InstallError> {
        let failed = |e: StoreError| InstallError::Failed(format!("the file could not be written: {e}"));
        self.path_of(&model.name).map_err(failed)?;
        // First, so that the model is never there without the words its licence asks for.
        let notice = self.dir.join(notice_of(&model.name));
        create_dirs(&self.dir, self.flush)
            .and_then(|()| atomic_write(&notice, model.notice.as_bytes(), self.flush))
            .map_err(published::not_written_store)?;
        let installed = published::install(&model.published, &self.dir, &model.name, self.flush, from, progress);
        if installed.is_err() && matches!(self.size(&model.name), Ok(None)) {
            let _ = remove_optional(&notice);
        }
        installed
    }

    fn path_of(&self, name: &str) -> Result<PathBuf> {
        let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
        if name.is_empty() || name.starts_with('.') || !name.bytes().all(plain) {
            return Err(StoreError::BadKey(name.to_owned()));
        }
        Ok(self.dir.join(name))
    }
}

fn notice_of(name: &str) -> String {
    format!("{name}.txt")
}

/// The path is never shown: `{:?}` prints `FaceModelsFolder`.
impl std::fmt::Debug for FaceModelsFolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FaceModelsFolder")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn model(bytes: &[u8]) -> (FaceModelFile, Vec<u8>) {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).unwrap();
        let gz = encoder.finish().unwrap();
        let sha256 = ring::digest::digest(&ring::digest::SHA256, &gz)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let published = PublishedFile {
            id: "a-1".into(),
            url: String::new(),
            size: gz.len() as u64,
            sha256,
            unpacked: bytes.len() as u64,
        };
        let file = FaceModelFile {
            name: "a_model.onnx".into(),
            published,
            notice: "made by somebody".into(),
        };
        (file, gz)
    }

    fn names(folder: &FaceModelsFolder) -> Vec<String> {
        let mut names = published::plain_files(&folder.dir).unwrap();
        names.sort();
        names
    }

    #[test]
    fn a_model_is_installed_with_its_notice_and_both_are_removed() {
        let cache = tempfile::tempdir().unwrap();
        let folder = FaceModelsFolder::in_cache(cache.path(), true);
        let (model, gz) = model(b"a model");
        assert_eq!(folder.size(&model.name).unwrap(), None);
        folder.install_from(&model, &mut gz.as_slice(), &mut |_| true).unwrap();
        assert_eq!(names(&folder), ["a_model.onnx", "a_model.onnx.txt"]);
        assert_eq!(fs::read(folder.for_helper().join("a_model.onnx")).unwrap(), b"a model");
        assert_eq!(folder.size(&model.name).unwrap(), Some(7));
        folder.remove(&model.name).unwrap();
        folder.remove(&model.name).unwrap();
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn a_model_with_other_bytes_or_a_cancelled_download_leaves_nothing() {
        let cache = tempfile::tempdir().unwrap();
        let folder = FaceModelsFolder::in_cache(cache.path(), true);
        let (model, mut gz) = model(b"a model");
        let stopped = folder.install_from(&model, &mut gz.as_slice(), &mut |_| false);
        assert_eq!(stopped, Err(InstallError::Cancelled));
        gz[4] ^= 1;
        let other = folder.install_from(&model, &mut gz.as_slice(), &mut |_| true);
        assert!(matches!(other, Err(InstallError::Failed(_))), "{other:?}");
        assert!(names(&folder).is_empty());
    }

    #[test]
    fn what_an_interrupted_download_left_is_removed_at_start() {
        let cache = tempfile::tempdir().unwrap();
        let folder = FaceModelsFolder::in_cache(cache.path(), true);
        folder.tidy().unwrap();
        fs::create_dir_all(&folder.dir).unwrap();
        for name in ["a_model.onnx", "b_model.onnx.part"] {
            fs::write(folder.dir.join(name), b"x").unwrap();
        }
        folder.tidy().unwrap();
        assert_eq!(names(&folder), ["a_model.onnx"]);
    }

    #[test]
    fn a_name_that_leads_elsewhere_is_refused() {
        let cache = tempfile::tempdir().unwrap();
        let folder = FaceModelsFolder::in_cache(cache.path(), true);
        for name in ["", "..", "../a", "a/b", ".part"] {
            assert!(folder.remove(name).is_err(), "{name}");
        }
    }
}
