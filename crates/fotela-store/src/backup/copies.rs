//! The sealed originals that a backup folder holds beside restic's files, for a library whose
//! originals are in a storage: `originals/<library id>/<xx>/<name>`, each byte for byte as it lay.
//! `<name>.damaged` is one that is known not to be whole, `<name>.<word>.part` one that is being
//! written.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Metadata};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use fotela_protocol::{ContentHash, LibraryId};
use fotela_seal::{ContainerReader, Kind, Scope};

use super::busy::Busy;
use crate::fsutil::{create_dirs, folders, io_err, remove_optional, sync_dir, unique_name};
use crate::upload::space_at;
use crate::{Result, StoreError, is_damage};

const ORIGINALS: &str = "originals";
const DAMAGED: &str = "damaged";
const PART: &str = "part";
/// How much is read between two looks at `stop`.
const PIECE: usize = 1 << 20;

/// The sealed originals beside restic's files in a backup folder.
pub struct Copies {
    folder: PathBuf,
    flush: bool,
    /// Without it the copies are only looked at, or whoever calls has asked.
    claim: Option<Arc<Busy>>,
    /// Folders whose entries changed since the last [`sync`](Self::sync).
    dirty: Mutex<BTreeSet<PathBuf>>,
}

/// What the folder has under one name. Lengths are of the sealed files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Have {
    pub whole: Option<u64>,
    pub damaged: Option<u64>,
}

/// One file among the copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub name: String,
    /// It is `<name>.damaged`.
    pub damaged: bool,
    pub len: u64,
    /// When it was written, by the clock of the folder's disk; none where that is not known.
    pub written: Option<SystemTime>,
}

/// What became of a copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyDone {
    /// Under its own name now.
    Whole { len: u64, blake3: [u8; 32] },
    /// Its content is not what the sidecar says, or it does not open. As `<name>.damaged`.
    Damaged { len: u64, blake3: [u8; 32] },
    /// In neither place.
    Missing,
}

/// What became of an original that was to be sent from its copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopySent {
    /// It is in the storage, with this length as it lies there.
    Sent { len: u64 },
    /// Its copy is not what the sidecar says. Nothing was sent.
    Damaged,
    /// It has no copy.
    Missing,
}

impl Copies {
    pub fn at(folder: &Path, flush: bool) -> Copies {
        Copies {
            folder: folder.to_owned(),
            flush,
            claim: None,
            dirty: Mutex::default(),
        }
    }

    /// The same for one who copies into it while `claim` is held.
    pub fn held(folder: &Path, flush: bool, claim: Arc<Busy>) -> Copies {
        Copies {
            claim: Some(claim),
            ..Copies::at(folder, flush)
        }
    }

    /// Whether the folder has any `originals/`.
    pub fn is_there(folder: &Path) -> Result<bool> {
        let path = folder.join(ORIGINALS);
        match fs::metadata(&path) {
            Ok(m) => Ok(m.is_dir()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    fn library(&self, library: &LibraryId) -> PathBuf {
        self.folder.join(ORIGINALS).join(library.as_str())
    }

    /// Where the whole copy of `name` lies.
    fn path(&self, library: &LibraryId, name: &str) -> Result<PathBuf> {
        let valid = name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !valid {
            return Err(StoreError::BadKey(name.to_owned()));
        }
        Ok(self.library(library).join(&name[..2]).join(name))
    }

    /// The libraries that have a folder here.
    pub fn libraries(&self) -> Result<Vec<LibraryId>> {
        let all = folders(&self.folder.join(ORIGINALS))?;
        let id = |dir: PathBuf| LibraryId::parse(dir.file_name()?.to_str()?).ok();
        Ok(all.into_iter().filter_map(id).collect())
    }

    /// Every file in the folders of one library: its folder, its name and what else is known.
    fn files(&self, library: &LibraryId) -> Result<Vec<(PathBuf, String, Metadata)>> {
        let mut out = Vec::new();
        for dir in folders(&self.library(library))? {
            for entry in fs::read_dir(&dir).map_err(io_err(&dir))? {
                let entry = entry.map_err(io_err(&dir))?;
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    // Renamed or removed meanwhile, by a backup that runs.
                    Err(e) if e.kind() == ErrorKind::NotFound => continue,
                    Err(e) => return Err(io_err(&entry.path())(e)),
                };
                if meta.is_file()
                    && let Some(name) = entry.file_name().to_str()
                {
                    out.push((dir.clone(), name.to_owned(), meta));
                }
            }
        }
        Ok(out)
    }

    /// Every copy of one library, from listing its folders once.
    pub fn found(&self, library: &LibraryId) -> Result<Vec<Found>> {
        let mut out = Vec::new();
        for (dir, file, meta) in self.files(library)? {
            let (name, damaged) = match file.strip_suffix(".damaged") {
                Some(name) => (name, true),
                None => (file.as_str(), false),
            };
            // Anything else, and a name in the wrong folder, is no copy.
            if !self.path(library, name).is_ok_and(|path| path.parent() == Some(&dir)) {
                continue;
            }
            out.push(Found {
                name: name.to_owned(),
                damaged,
                len: meta.len(),
                written: meta.modified().ok(),
            });
        }
        Ok(out)
    }

    /// The same, by name.
    pub fn have(&self, library: &LibraryId) -> Result<BTreeMap<String, Have>> {
        let mut out: BTreeMap<String, Have> = BTreeMap::new();
        for one in self.found(library)? {
            let have = out.entry(one.name).or_default();
            *(if one.damaged { &mut have.damaged } else { &mut have.whole }) = Some(one.len);
        }
        Ok(out)
    }

    fn file(&self, library: &LibraryId, name: &str, damaged: bool) -> Result<PathBuf> {
        let path = self.path(library, name)?;
        Ok(if damaged { path.with_extension(DAMAGED) } else { path })
    }

    fn changed(&self, path: &Path) {
        let dir = path.parent().expect("a folder of names");
        self.dirty.lock().unwrap().insert(dir.to_owned());
    }

    pub fn remove(&self, library: &LibraryId, name: &str, damaged: bool) -> Result<()> {
        let path = self.file(library, name, damaged)?;
        remove_optional(&path)?;
        self.changed(&path);
        Ok(())
    }

    /// Calls the copy damaged, in place of one that was called so before, or whole again.
    pub fn call(&self, library: &LibraryId, name: &str, damaged: bool) -> Result<()> {
        let (from, to) = (self.file(library, name, !damaged)?, self.file(library, name, damaged)?);
        fs::rename(&from, &to).map_err(io_err(&from))?;
        self.changed(&to);
        Ok(())
    }

    /// The BLAKE3 of a copy as it lies, read to the end it has. Needs no key.
    pub fn blake3(&self, library: &LibraryId, name: &str, damaged: bool) -> Result<[u8; 32]> {
        let path = self.file(library, name, damaged)?;
        let read = || {
            let mut file = File::open(&path)?;
            let len = file.metadata()?.len();
            let mut hasher = blake3::Hasher::new();
            match io::copy(&mut file, &mut hasher)? {
                read if read == len => Ok(*hasher.finalize().as_bytes()),
                _ => Err(io::Error::new(ErrorKind::UnexpectedEof, "it ended before its length")),
            }
        };
        read().map_err(io_err(&path))
    }

    /// The same for one name.
    pub fn look(&self, library: &LibraryId, name: &str) -> Result<Have> {
        let path = self.path(library, name)?;
        let len = |path: &Path| match fs::symlink_metadata(path) {
            Ok(m) => Ok(m.is_file().then_some(m.len())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(path)(e)),
        };
        Ok(Have {
            whole: len(&path)?,
            damaged: len(&path.with_extension(DAMAGED))?,
        })
    }

    /// Bytes free on the folder's disk; none where that is not known.
    pub fn room(&self) -> Result<Option<u64>> {
        Ok(space_at(&self.folder)?.map(|(free, _)| free))
    }

    /// Removes `*.part` files that an earlier run left.
    pub fn tidy(&self, library: &LibraryId) -> Result<()> {
        for (dir, name, _) in self.files(library)? {
            if name.ends_with(".part") {
                remove_optional(&dir.join(name))?;
            }
        }
        Ok(())
    }

    /// Flushes the folders that changed.
    pub fn sync(&self) -> Result<()> {
        let dirty = std::mem::take(&mut *self.dirty.lock().unwrap());
        for dir in dirty.iter().filter(|_| self.flush) {
            sync_dir(dir)?;
        }
        Ok(())
    }

    /// Copies the sealed file `source`, which lies at `from`, to `name`, and checks on the way that
    /// its content is `hash`. None when `stop` was set.
    #[allow(clippy::too_many_arguments, reason = "one reading needs each of them")]
    pub(crate) fn take(
        &self,
        library: &LibraryId,
        name: &str,
        scope: &Scope,
        source: impl Read + Seek,
        from: &Path,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        let path = self.path(library, name)?;
        let dir = path.parent().expect("a folder of names");
        create_dirs(dir, self.flush)?;
        // Declared before the file: on Windows a file that is open is not removed.
        // With a word of its own: one who lost the folder in its sleep may still write another.
        let part = Part(path.with_extension(format!("{}.{PART}", unique_name(""))));
        let file = File::create(&part.0).map_err(io_err(&part.0))?;
        let tee = Tee::new(source, Some(&file));
        let Some(done) = tee.check(scope, name, hash, stop, from, &part.0)? else {
            return Ok(None);
        };
        if self.flush {
            file.sync_all().map_err(io_err(&part.0))?;
        }
        drop(file);
        // Copying one may have taken so long that the folder is somebody else's by now.
        if let Some(claim) = &self.claim
            && !claim.is_ours()?
        {
            return Err(StoreError::Other("another program took the backup folder over".into()));
        }
        let damaged = path.with_extension(DAMAGED);
        let is_whole = matches!(done, CopyDone::Whole { .. });
        // A damaged one takes no name: a whole copy that is there stays.
        let to = if is_whole { &path } else { &damaged };
        fs::rename(&part.0, to).map_err(io_err(to))?;
        self.changed(&path);
        if is_whole {
            remove_optional(&damaged)?;
        }
        Ok(Some(done))
    }

    /// Copies the copy of `name`, or the one that is called damaged where there is no other, to
    /// its place in the data directory at `data`. `Whole` when it is the file with this BLAKE3,
    /// `Damaged` when it is another, which is there all the same. `go_on` is told of each piece;
    /// none once it said no.
    pub fn bring_out(
        &self,
        library: &LibraryId,
        name: &str,
        data: &Path,
        blake3: &[u8; 32],
        go_on: &mut dyn FnMut(u64) -> bool,
    ) -> Result<Option<CopyDone>> {
        let own = self.path(library, name)?;
        let aside = own.with_extension(DAMAGED);
        let open = |path: PathBuf| match File::open(&path) {
            Ok(file) => Ok(Some((file, path))),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        };
        let found = match open(own)? {
            Some(found) => Some(found),
            None => open(aside)?,
        };
        let Some((mut source, from)) = found else {
            return Ok(Some(CopyDone::Missing));
        };
        let to = data.join(ORIGINALS).join(library.as_str()).join(&name[..2]).join(name);
        create_dirs(to.parent().expect("a folder of names"), self.flush)?;
        // Declared before the file, as in `take`.
        let part = Part(to.with_extension(PART));
        let mut file = File::create(&part.0).map_err(io_err(&part.0))?;
        let expected = source.metadata().map_err(io_err(&from))?.len();
        let mut hasher = blake3::Hasher::new();
        let mut piece = vec![0; PIECE];
        let mut len = 0;
        loop {
            let n = match source.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_err(&from)(e)),
            };
            file.write_all(&piece[..n]).map_err(io_err(&part.0))?;
            hasher.update(&piece[..n]);
            len += n as u64;
            if !go_on(n as u64) {
                return Ok(None);
            }
        }
        if len != expected {
            let short = io::Error::new(ErrorKind::UnexpectedEof, "it ended before its length");
            return Err(io_err(&from)(short));
        }
        if self.flush {
            file.sync_all().map_err(io_err(&part.0))?;
        }
        drop(file);
        fs::rename(&part.0, &to).map_err(io_err(&to))?;
        self.changed(&to);
        let is = *hasher.finalize().as_bytes();
        Ok(Some(match is == *blake3 {
            true => CopyDone::Whole { len, blake3: is },
            false => CopyDone::Damaged { len, blake3: is },
        }))
    }

    /// The copy as it lies.
    pub(crate) fn open(&self, library: &LibraryId, name: &str, damaged: bool) -> Result<File> {
        let path = self.file(library, name, damaged)?;
        File::open(&path).map_err(io_err(&path))
    }

    /// Reads the copy under `name`, or the one that is called damaged, and checks it as
    /// [`take`](Self::take) does.
    pub(crate) fn check(
        &self,
        library: &LibraryId,
        name: &str,
        damaged: bool,
        scope: &Scope,
        hash: &ContentHash,
        stop: &AtomicBool,
    ) -> Result<Option<CopyDone>> {
        let path = self.file(library, name, damaged)?;
        let file = match File::open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Some(CopyDone::Missing)),
            Err(e) => return Err(io_err(&path)(e)),
        };
        Tee::new(file, None).check(scope, name, hash, stop, &path, &path)
    }
}

/// A file that is removed unless it was renamed.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Lies between a sealed file and whoever reads it, so that one reading gives the copy, its BLAKE3
/// and the content. What is read is written to the copy at the same place. The hash goes on only
/// with what comes next: the last piece, which is read first, is hashed when it is read again.
struct Tee<'a, R> {
    from: R,
    copy: Option<&'a File>,
    at: u64,
    len: u64,
    hashed: u64,
    blake3: blake3::Hasher,
    /// Why the copy could not be written, which whoever reads must not take for the file's fault.
    failed: Option<io::Error>,
}

impl<'a, R: Read + Seek> Tee<'a, R> {
    fn new(from: R, copy: Option<&'a File>) -> Self {
        Self {
            from,
            copy,
            at: 0,
            len: 0,
            hashed: 0,
            blake3: blake3::Hasher::new(),
            failed: None,
        }
    }

    /// Reads the whole file and says what it is. `from` and `to` are for the errors.
    fn check(
        mut self,
        scope: &Scope,
        name: &str,
        hash: &ContentHash,
        stop: &AtomicBool,
        from: &Path,
        to: &Path,
    ) -> Result<Option<CopyDone>> {
        let mut piece = vec![0; PIECE];
        let whole = match self.is_the_photo(scope, name, hash, stop, &mut piece) {
            Ok(Some(whole)) => whole,
            Ok(None) => return Ok(None),
            Err(e) if self.failed.is_none() && is_damage(&e) => false,
            Err(e) => return Err(self.error(e, from, to)),
        };
        if !whole {
            // The rest as it is, so that the damaged copy is complete too.
            (self.seek(SeekFrom::Start(self.hashed))).map_err(io_err(from))?;
            loop {
                if stop.load(Ordering::SeqCst) {
                    return Ok(None);
                }
                match self.read(&mut piece) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => return Err(self.error(e, from, to)),
                }
            }
        }
        if self.hashed != self.len {
            let short = io::Error::new(ErrorKind::UnexpectedEof, "the file is shorter than it was");
            return Err(io_err(from)(short));
        }
        let (len, blake3) = (self.len, *self.blake3.finalize().as_bytes());
        Ok(Some(match whole {
            true => CopyDone::Whole { len, blake3 },
            false => CopyDone::Damaged { len, blake3 },
        }))
    }

    /// Opens the file and reads its content; none when `stop` was set.
    fn is_the_photo(
        &mut self,
        scope: &Scope,
        name: &str,
        hash: &ContentHash,
        stop: &AtomicBool,
        piece: &mut [u8],
    ) -> io::Result<Option<bool>> {
        let mut reader = ContainerReader::open(scope, Kind::Original, name, self)?;
        let mut content = blake3::Hasher::new();
        loop {
            if stop.load(Ordering::SeqCst) {
                return Ok(None);
            }
            match reader.read(piece)? {
                0 => break,
                n => content.update(&piece[..n]),
            };
        }
        Ok(Some(ContentHash::from_bytes(content.finalize().as_bytes()) == *hash))
    }

    fn error(&mut self, e: io::Error, from: &Path, to: &Path) -> StoreError {
        match self.failed.take() {
            Some(failed) => io_err(to)(failed),
            None => StoreError::away(&e).unwrap_or_else(|| io_err(from)(e)),
        }
    }
}

impl<R: Read + Seek> Read for Tee<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let at = self.at;
        let n = self.from.read(buf)?;
        if let Some(mut copy) = self.copy
            && let Err(e) = copy.seek(SeekFrom::Start(at)).and_then(|_| copy.write_all(&buf[..n]))
        {
            self.failed = Some(e);
            return Err(io::Error::other("the copy cannot be written"));
        }
        self.at += n as u64;
        if at <= self.hashed && self.at > self.hashed {
            self.blake3.update(&buf[(self.hashed - at) as usize..n]);
            self.hashed = self.at;
        }
        Ok(n)
    }
}

impl<R: Read + Seek> Seek for Tee<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = self.from.seek(to)?;
        if to == SeekFrom::End(0) {
            self.len = self.at;
        }
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use fotela_protocol::{LibraryDoc, Locator, Slug, Timestamp};
    use fotela_seal::{RecoveryCode, Typed};

    use super::*;
    use crate::backup::busy::Taken;
    use crate::s3::pretend::{Pretend, Trouble};
    use crate::s3::{Client, Patience};
    use crate::{BlobStore, Durability, Fence, Keys, NameHint, SealedStore, Storage, Stores};

    const PATIENCE: Patience = Patience {
        connect: Duration::from_secs(5),
        stall: Duration::from_millis(500),
        answer: Duration::from_millis(500),
        piece: Duration::from_millis(500),
        pause: Duration::from_millis(5),
    };
    /// What a whole chunk of 1 MiB takes in a sealed file, and the head before the first.
    const CHUNK: usize = (1 << 20) + 16;
    const HEAD: usize = fotela_seal::HEADER_LEN;

    /// A data directory with a storage, and a backup folder.
    struct World {
        storage: Pretend,
        data: tempfile::TempDir,
        folder: tempfile::TempDir,
        stores: Stores,
        copies: Copies,
        lib: LibraryId,
    }

    impl World {
        fn new() -> Self {
            let (storage, data) = (Pretend::start(), tempfile::tempdir().unwrap());
            let passphrase = Typed::new("eight green bicycles sang").new_passphrase().unwrap();
            let keys = Keys::create(data.path(), &passphrase, &RecoveryCode::random().unwrap(), crate::Cost::NONE).unwrap();
            let client = Client::new(storage.access("photos"), PATIENCE).unwrap();
            let mut stores = SealedStore::open(data.path(), data.path(), Durability::Flush, Fence::new(), keys)
                .and_then(|store| store.with_storage(Some(Storage::new(client))))
                .and_then(Stores::sealed)
                .unwrap();
            let lib = LibraryId::from_u128(42 << 64 | 7);
            stores
                .create_library(&LibraryDoc {
                    v: 1,
                    library_id: lib.clone(),
                    slug: Slug::parse("marmalade").unwrap(),
                    name: "The Marmalade Family".into(),
                    created_at: Timestamp::from_unix_seconds(0),
                    external_root: None,
                })
                .unwrap();
            let folder = tempfile::tempdir().unwrap();
            let copies = Copies::at(folder.path(), true);
            Self {
                storage,
                data,
                folder,
                stores,
                copies,
                lib,
            }
        }

        /// Imports a photo, which stays here until it is moved.
        fn put(&self, content: &[u8]) -> Original {
            let staged = self.stores.stage(&self.lib, &mut &content[..]).unwrap();
            self.stores.sync_staged(&[&staged]).unwrap();
            let hash = staged.hash.clone();
            let hint = NameHint {
                captured: None,
                ext: "jpg",
                stem_of: None,
                purged: 0,
            };
            let loc = self.stores.commit(&self.lib, staged, &hint).unwrap().locator;
            Original {
                name: self.stores.copy_name(&loc).unwrap(),
                loc,
                hash,
            }
        }

        fn moved(&self, content: &[u8]) -> Original {
            let photo = self.put(content);
            self.stores.move_original(&self.lib, &photo.loc).unwrap();
            assert!(!self.here(&photo).exists());
            photo
        }

        fn here(&self, photo: &Original) -> PathBuf {
            let lib = self.data.path().join("originals").join(self.lib.as_str());
            lib.join(&photo.name[..2]).join(&photo.name)
        }

        fn there(&self, photo: &Original) -> String {
            format!("photos/{}/{}/{}", self.lib.as_str(), &photo.name[..2], photo.name)
        }

        fn copy(&self, photo: &Original) -> Result<Option<CopyDone>> {
            let stop = AtomicBool::new(false);
            self.stores
                .copy_original(&self.copies, &self.lib, &photo.loc, &photo.hash, &stop)
        }

        fn check(&self, photo: &Original) -> CopyDone {
            let stop = AtomicBool::new(false);
            let done = self
                .stores
                .check_copy(&self.copies, &self.lib, &photo.loc, &photo.hash, &stop);
            done.unwrap().unwrap()
        }

        fn at(&self, photo: &Original) -> PathBuf {
            let lib = self.folder.path().join("originals").join(self.lib.as_str());
            lib.join(&photo.name[..2]).join(&photo.name)
        }

        /// Every file in the backup folder's copies, by name.
        fn files(&self) -> Vec<String> {
            let mut names: Vec<_> = (self.copies.files(&self.lib).unwrap().into_iter())
                .map(|(_, name, _)| name)
                .collect();
            names.sort();
            names
        }

        fn have(&self, photo: &Original) -> Have {
            let have = self.copies.look(&self.lib, &photo.name).unwrap();
            let listed = self.copies.have(&self.lib).unwrap();
            assert_eq!(listed.get(&photo.name).copied().unwrap_or_default(), have);
            have
        }
    }

    struct Original {
        name: String,
        loc: Locator,
        hash: ContentHash,
    }

    fn content(len: usize) -> Vec<u8> {
        (0..len).map(|n| (n * 31 % 253) as u8).collect()
    }

    fn whole(sealed: &[u8]) -> Option<CopyDone> {
        Some(CopyDone::Whole {
            len: sealed.len() as u64,
            blake3: *blake3::hash(sealed).as_bytes(),
        })
    }

    fn damaged(sealed: &[u8]) -> Option<CopyDone> {
        Some(CopyDone::Damaged {
            len: sealed.len() as u64,
            blake3: *blake3::hash(sealed).as_bytes(),
        })
    }

    #[test]
    fn an_original_in_the_storage_and_one_that_waits_here_are_copied_byte_for_byte() {
        let w = World::new();
        assert!(!Copies::is_there(w.folder.path()).unwrap());
        let (away, waiting) = (w.moved(&content(70_000)), w.put(&content(2_500_000)));
        for (photo, sealed) in [
            (&away, w.storage.file(&w.there(&away)).unwrap()),
            (&waiting, fs::read(w.here(&waiting)).unwrap()),
        ] {
            assert_eq!(w.copy(photo).unwrap(), whole(&sealed));
            assert!(fs::read(w.at(photo)).unwrap() == sealed);
            assert_eq!(w.have(photo).whole, Some(sealed.len() as u64));
            assert_eq!(Some(w.check(photo)), whole(&sealed));
        }
        assert!(Copies::is_there(w.folder.path()).unwrap());
        assert_eq!(w.files().len(), 2);
        assert!(w.here(&waiting).exists(), "copying moves nothing");
        w.copies.sync().unwrap();
    }

    #[test]
    fn the_blake3_is_that_of_the_sealed_file() {
        let w = World::new();
        for len in [0, 1, 1 << 20, (3 << 20) + 5] {
            for photo in [w.put(&content(len)), w.moved(&content(len + 7))] {
                let done = w.copy(&photo).unwrap();
                let sealed = w.storage.file(&w.there(&photo)).or_else(|| fs::read(w.here(&photo)).ok());
                assert_eq!(done, whole(&sealed.unwrap()), "{len}");
            }
        }
    }

    #[test]
    fn a_damaged_original_is_copied_whole_as_damaged_and_takes_no_name() {
        let w = World::new();
        let mut photos = 0;
        // The head, the first, a middle and the last chunk.
        for at in [3, HEAD + 100, HEAD + CHUNK + 100, HEAD + 3 * CHUNK + 1] {
            for moved in [false, true] {
                photos += 1;
                let bytes = content((3 << 20) + 5 + photos);
                let photo = if moved { w.moved(&bytes) } else { w.put(&bytes) };
                let mut sealed = match moved {
                    true => w.storage.file(&w.there(&photo)).unwrap(),
                    false => fs::read(w.here(&photo)).unwrap(),
                };
                sealed[at] ^= 1;
                match moved {
                    true => w.storage.set_file(&w.there(&photo), Some(&sealed)),
                    false => fs::write(w.here(&photo), &sealed).unwrap(),
                }
                assert_eq!(w.copy(&photo).unwrap(), damaged(&sealed), "{at} {moved}");
                assert!(fs::read(w.at(&photo).with_extension("damaged")).unwrap() == sealed);
                let have = w.have(&photo);
                assert_eq!((have.whole, have.damaged), (None, Some(sealed.len() as u64)));
                assert_eq!(w.check(&photo), CopyDone::Missing, "it takes no name");
            }
        }
        // One that lost its end, down to less than a head.
        for len in [HEAD + CHUNK, HEAD - 1, 0] {
            photos += 1;
            let photo = w.put(&content((3 << 20) + photos));
            let mut sealed = fs::read(w.here(&photo)).unwrap();
            sealed.truncate(len);
            fs::write(w.here(&photo), &sealed).unwrap();
            assert_eq!(w.copy(&photo).unwrap(), damaged(&sealed), "{len}");
        }
        // One that opens and is not the photo its sidecar names.
        let mut photo = w.put(b"a photo");
        photo.hash = w.put(b"another").hash;
        let sealed = fs::read(w.here(&photo)).unwrap();
        assert_eq!(w.copy(&photo).unwrap(), damaged(&sealed));
        assert_eq!(w.have(&photo).whole, None);
    }

    #[test]
    fn a_whole_copy_takes_the_place_of_a_damaged_one() {
        let w = World::new();
        let photo = w.put(&content(5000));
        let sealed = fs::read(w.here(&photo)).unwrap();
        let mut wrong = sealed.clone();
        wrong[HEAD + 9] ^= 1;
        fs::write(w.here(&photo), &wrong).unwrap();
        assert_eq!(w.copy(&photo).unwrap(), damaged(&wrong));

        fs::write(w.here(&photo), &sealed).unwrap();
        assert_eq!(w.copy(&photo).unwrap(), whole(&sealed));
        let have = w.have(&photo);
        assert_eq!((have.whole, have.damaged), (Some(sealed.len() as u64), None));

        fs::write(w.here(&photo), &wrong).unwrap();
        assert_eq!(w.copy(&photo).unwrap(), damaged(&wrong));
        assert!(fs::read(w.at(&photo)).unwrap() == sealed, "the whole one stays");
        assert_eq!(w.have(&photo).damaged, Some(wrong.len() as u64));

        // Checking the copy moves nothing, whatever it finds.
        fs::write(w.at(&photo), &wrong).unwrap();
        let files = w.files();
        assert_eq!(Some(w.check(&photo)), damaged(&wrong));
        assert_eq!(w.files(), files);
    }

    #[test]
    fn a_storage_that_goes_away_half_way_leaves_nothing_and_is_not_called_damage() {
        let w = World::new();
        let photo = w.moved(&content((3 << 20) + 5));
        // The head and the last chunk come, then a part of the rest, and then nothing answers.
        w.storage.trouble(Trouble {
            cut_reads: Some(1_500_000),
            leaves_after: Some(3),
            ..Default::default()
        });
        w.storage.asked();
        let done = w.copy(&photo);
        assert!(matches!(done, Err(StoreError::Unreachable(_))), "{done:?}");
        assert_eq!(w.storage.asked().len(), 3, "it was half way");
        assert_eq!(w.files(), Vec::<String>::new());

        // And one that does not answer from the start.
        w.storage.trouble(Trouble {
            away: true,
            ..Default::default()
        });
        assert!(matches!(w.copy(&photo), Err(StoreError::Unreachable(_))));
        assert_eq!(w.files(), Vec::<String>::new());
    }

    #[test]
    fn a_photo_that_is_in_neither_place_is_missing() {
        let w = World::new();
        let (here, away) = (w.put(b"here"), w.moved(b"away"));
        fs::remove_file(w.here(&here)).unwrap();
        w.storage.set_file(&w.there(&away), None);
        for photo in [here, away] {
            assert_eq!(w.copy(&photo).unwrap(), Some(CopyDone::Missing));
            assert_eq!(w.check(&photo), CopyDone::Missing);
            assert_eq!(w.have(&photo), Have::default());
        }
        assert_eq!(w.files(), Vec::<String>::new());
    }

    #[test]
    fn each_byte_is_fetched_once_but_for_the_last_chunk() {
        let w = World::new();
        let (small, large) = (w.moved(&content(100)), w.moved(&content((3 << 20) + 5)));
        // The storage says what was asked for and not how much of it: a second reading of the file
        // would show as further requests.
        for (photo, requests) in [(small, 1), (large, 3)] {
            w.storage.asked();
            assert!(matches!(w.copy(&photo).unwrap(), Some(CopyDone::Whole { .. })));
            let asked = w.storage.asked();
            let get = format!("GET {}", w.there(&photo));
            assert_eq!(asked, vec![get; requests]);
        }
    }

    #[test]
    fn a_file_that_was_not_finished_is_no_copy_and_is_removed() {
        let w = World::new();
        let photo = w.put(&content(3 << 20));
        let stop = AtomicBool::new(true);
        let done = w.stores.copy_original(&w.copies, &w.lib, &photo.loc, &photo.hash, &stop);
        assert_eq!(done.unwrap(), None);
        assert_eq!(w.files(), Vec::<String>::new());

        // One that an earlier run left.
        let part = w.at(&photo).with_extension("part");
        fs::write(&part, b"half of it").unwrap();
        assert_eq!(w.have(&photo), Have::default());
        assert!(w.copies.have(&w.lib).unwrap().is_empty());
        assert_eq!(w.check(&photo), CopyDone::Missing);
        w.copies.tidy(&w.lib).unwrap();
        assert!(!part.exists());
    }

    impl World {
        fn send(&self, photo: &Original) -> Result<Option<CopySent>> {
            let stop = AtomicBool::new(false);
            self.stores.send_copy(&self.copies, &self.lib, &photo.loc, &photo.hash, &stop)
        }

        /// A photo that is only a copy, and that copy.
        fn only_a_copy(&self, len: usize) -> (Original, Vec<u8>) {
            let photo = self.moved(&content(len));
            self.copy(&photo).unwrap();
            self.storage.set_file(&self.there(&photo), None);
            let sealed = fs::read(self.at(&photo)).unwrap();
            (photo, sealed)
        }
    }

    fn sent(sealed: &[u8]) -> Option<CopySent> {
        let len = sealed.len() as u64;
        Some(CopySent::Sent { len })
    }

    #[test]
    fn a_copy_is_sent_as_it_lies_and_nothing_comes_into_the_data_directory() {
        let w = World::new();
        for len in [0, 70_000, 2_500_000] {
            let (photo, sealed) = w.only_a_copy(len);
            for _ in 0..2 {
                assert_eq!(w.send(&photo).unwrap(), sent(&sealed));
                assert!(w.storage.file(&w.there(&photo)).unwrap() == sealed);
            }
            assert!(!w.here(&photo).exists());
            assert_eq!(w.stores.stat(&w.lib, &photo.loc).unwrap().unwrap().len, len as u64);
        }
    }

    #[test]
    fn a_file_of_another_length_is_replaced_by_the_copy() {
        let w = World::new();
        let (photo, sealed) = w.only_a_copy(70_000);
        w.storage.set_file(&w.there(&photo), Some(&sealed[..500]));
        assert_eq!(w.send(&photo).unwrap(), sent(&sealed));
        assert!(w.storage.file(&w.there(&photo)).unwrap() == sealed);
    }

    #[test]
    fn a_copy_that_is_not_the_photo_is_not_sent_and_one_put_aside_that_is_whole_is() {
        let w = World::new();
        let (photo, sealed) = w.only_a_copy(70_000);
        let aside = w.at(&photo).with_extension("damaged");
        fs::rename(w.at(&photo), &aside).unwrap();
        assert_eq!(w.send(&photo).unwrap(), sent(&sealed));

        w.storage.set_file(&w.there(&photo), None);
        let mut wrong = sealed;
        wrong[HEAD + 100] ^= 1;
        fs::write(&aside, wrong).unwrap();
        assert_eq!(w.send(&photo).unwrap(), Some(CopySent::Damaged));
        fs::remove_file(&aside).unwrap();
        assert_eq!(w.send(&photo).unwrap(), Some(CopySent::Missing));
        assert_eq!(w.storage.file(&w.there(&photo)), None);
    }

    #[test]
    fn a_lost_answer_does_not_fail_what_was_sent_and_a_storage_that_is_away_does() {
        let w = World::new();
        let (photo, sealed) = w.only_a_copy(70_000);
        w.storage.trouble(Trouble {
            lost_answers: 1,
            ..Default::default()
        });
        assert_eq!(w.send(&photo).unwrap(), sent(&sealed));
        w.storage.set_file(&w.there(&photo), None);
        w.storage.trouble(Trouble {
            away: true,
            ..Default::default()
        });
        assert!(matches!(w.send(&photo), Err(StoreError::Unreachable(_))));
    }

    #[test]
    fn one_who_lost_the_folder_while_copying_changes_nothing_in_it() {
        let w = World::new();
        let (kept, new) = (w.moved(&content(70_000)), w.moved(&content(80_000)));
        w.copy(&kept).unwrap();
        let Taken::Got(claim) = Busy::take(w.folder.path(), "backup").unwrap() else {
            panic!("nobody has it");
        };
        let held = Copies::held(w.folder.path(), true, Arc::new(claim));
        let copy = |photo: &Original| {
            let stop = AtomicBool::new(false);
            w.stores.copy_original(&held, &w.lib, &photo.loc, &photo.hash, &stop)
        };
        assert!(matches!(copy(&kept), Ok(Some(CopyDone::Whole { .. }))));

        fs::write(w.folder.path().join("originals/.busy/9"), "another\nbackup\n1\n").unwrap();
        // What the other one is writing, and a damaged copy it may have put aside.
        let theirs = w.at(&new).with_extension("1-2-3.part");
        fs::create_dir_all(theirs.parent().unwrap()).unwrap();
        fs::write(&theirs, b"half of it").unwrap();
        fs::write(w.at(&kept).with_extension("damaged"), b"put aside").unwrap();
        let before = w.files();
        for photo in [&kept, &new] {
            assert!(copy(photo).is_err());
            assert_eq!(w.files(), before);
        }
    }
}
