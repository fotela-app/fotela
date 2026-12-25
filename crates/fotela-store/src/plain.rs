//! Plaintext store (design doc §5): originals in a readable date tree, JSON
//! sidecars mirroring it, JSON Lines journal.

use crate::fsutil::{
    TMP_PREFIX, atomic_write, atomic_write_private, io_err, read_optional, remove_optional, safe_join, sync_dir, unique_name,
};
use crate::{
    BlobRead, BlobStat, BlobStore, Capabilities, Committed, DerivedStore, DocScope, Fence, JournalEntry, JournalInfo, MetaStore,
    NameHint, Result, SegmentInfo, Staged, StoreError, UPLOAD_PREFIX, UploadArea, UploadId,
};
use fotela_protocol::journal::{parse_segment_file_name, segment_file_name};
use fotela_protocol::{
    AssetId, BACKUP_DOC, ContentHash, LibraryDoc, LibraryId, Locator, PrevSegment, SegmentHeader, SidecarKey, Slug,
};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

const STAGING: &str = ".staging";
const LOCATOR_PREFIX: &str = "p:";
const EXTERNAL_LOCATOR_PREFIX: &str = "x:";
const LIBRARY_DOC: &str = "library.json";

/// The journal of one library, as files.
#[derive(Default)]
pub(crate) struct JournalFiles {
    pub sealed: Vec<String>,
    /// The name and the whole records of the segment still written to.
    pub current: Option<(String, Vec<u8>)>,
}

/// Whether writes are flushed to stable storage before they are relied on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Durability {
    /// Every guarantee in design doc §6 holds. The default.
    Flush,
    /// Never call fsync. For tests and throw-away data only: after a power
    /// loss the data directory may be inconsistent in ways `verify` reports.
    Skip,
}

pub struct PlainStore {
    root: PathBuf,
    /// `<cache folder>/derived`; the data root unless `open_in` says otherwise.
    derived_root: PathBuf,
    durability: Durability,
    libs: RwLock<HashMap<LibraryId, Slug>>,
    /// Directories whose entries changed since the last `sync_dirs`.
    dirty: Mutex<BTreeSet<PathBuf>>,
    /// Serialises journal writers and caches the tail position.
    journal: Mutex<HashMap<LibraryId, Tail>>,
    /// Checked first by every method that writes the truth (design §29, D5).
    fence: Fence,
    /// The search vector tables opened so far, each once.
    pub(crate) vector_tables: crate::vectors::Tables,
}

#[derive(Debug, Clone)]
struct Tail {
    path: PathBuf,
    first_seq: u64,
    records: u64,
    bytes: u64,
}

impl Tail {
    fn last_seq(&self) -> u64 {
        self.first_seq + self.records - 1
    }
}

fn hash_file(path: &Path) -> Result<ContentHash> {
    let mut f = File::open(path).map_err(io_err(path))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(io_err(path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(ContentHash::from_bytes(hasher.finalize().as_bytes()))
}

fn hidden(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_none_or(|s| s.starts_with('.'))
}

impl PlainStore {
    /// Open the store rooted at a data directory, creating the top-level
    /// directories if needed and picking up every library found on disk.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self> {
        Self::open_with(root, Durability::Flush)
    }

    pub fn open_with(root: impl Into<PathBuf>, durability: Durability) -> Result<Self> {
        let root = root.into();
        Self::open_in(root.clone(), root, durability)
    }

    /// Like `open_with`, but `derived/` (the thumbnail cache) lives in `cache_dir`.
    pub fn open_in(root: impl Into<PathBuf>, cache_dir: impl Into<PathBuf>, durability: Durability) -> Result<Self> {
        let root = root.into();
        let derived_root = cache_dir.into().join("derived");
        for dir in ["originals", "meta"] {
            let p = root.join(dir);
            fs::create_dir_all(&p).map_err(io_err(&p))?;
        }
        let store = Self {
            root,
            derived_root,
            durability,
            libs: RwLock::new(HashMap::new()),
            dirty: Mutex::new(BTreeSet::new()),
            journal: Mutex::new(HashMap::new()),
            fence: Fence::new(),
            vector_tables: Default::default(),
        };
        for doc in store.libraries()? {
            store.libs.write().unwrap().insert(doc.library_id, doc.slug);
        }
        Ok(store)
    }

    /// Use `fence` from now on: once it is closed, every method that writes the
    /// truth refuses with [`StoreError::Fenced`] before it touches anything.
    pub fn with_fence(mut self, fence: Fence) -> Self {
        self.fence = fence;
        self
    }

    /// The bytes of every file under `derived/`, of every library and kind: what
    /// the caches made from the originals take. Walks the folder without
    /// following a symbolic link; what cannot be read, or is removed while it
    /// is walked, is not counted. Slow on a large library: not for a request.
    pub fn derived_bytes(&self) -> u64 {
        walkdir::WalkDir::new(&self.derived_root)
            .into_iter()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.file_type().is_file())
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    }

    /// Every library described under `meta/`, sorted by slug.
    pub fn libraries(&self) -> Result<Vec<LibraryDoc>> {
        let meta = self.root.join("meta");
        let mut out = Vec::new();
        for entry in fs::read_dir(&meta).map_err(io_err(&meta))? {
            let entry = entry.map_err(io_err(&meta))?;
            // A stray file (a probe left by a crash, say) is not a library.
            // `is_dir` follows a symbolic link, as reading `library.json` did.
            if hidden(&entry.file_name()) || !entry.path().is_dir() {
                continue;
            }
            let path = entry.path().join(LIBRARY_DOC);
            if let Some(bytes) = read_optional(&path)? {
                let doc = LibraryDoc::parse(&bytes)?;
                if entry.file_name().to_str() != Some(doc.slug.as_str()) {
                    return Err(StoreError::Other(format!(
                        "{} describes library {:?} but sits in a directory of another name",
                        path.display(),
                        doc.slug.as_str()
                    )));
                }
                out.push(doc);
            }
        }
        out.sort_by(|a, b| a.slug.cmp(&b.slug));
        Ok(out)
    }

    /// The directories the open-time probe checks: the data root, `meta/`,
    /// `originals/`, and the `.staging` folder of each internal library that has
    /// one. Nothing of an external library.
    pub fn probe_dirs(&self) -> Result<Vec<PathBuf>> {
        let mut out = vec![self.root.clone(), self.root.join("meta"), self.root.join("originals")];
        for doc in self.libraries()? {
            if doc.external_root.is_none() {
                let staging = self.root.join("originals").join(doc.slug.as_str()).join(STAGING);
                if staging.is_dir() {
                    out.push(staging);
                }
            }
        }
        Ok(out)
    }

    pub fn create_library(&self, doc: &LibraryDoc) -> Result<()> {
        self.fence.check()?;
        let meta = self.root.join("meta").join(doc.slug.as_str());
        if meta.join(LIBRARY_DOC).exists() {
            return Err(StoreError::Other(format!("library {:?} already exists", doc.slug.as_str())));
        }
        let mut dirs = vec![meta.join("assets"), meta.join("journal")];
        if doc.external_root.is_none() {
            dirs.push(self.root.join("originals").join(doc.slug.as_str()).join(STAGING));
        }
        for dir in dirs {
            fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        }
        self.write_atomic(&meta.join(LIBRARY_DOC), &doc.to_bytes())?;
        self.flush_dir(&self.root.join("meta"))?;
        self.flush_dir(&self.root.join("originals"))?;
        self.libs.write().unwrap().insert(doc.library_id.clone(), doc.slug.clone());
        Ok(())
    }

    /// Knows a library that another store on this data directory created; writes nothing.
    pub(crate) fn open_library(&self, doc: &LibraryDoc) {
        self.libs.write().unwrap().insert(doc.library_id.clone(), doc.slug.clone());
    }

    fn flush(&self) -> bool {
        self.durability == Durability::Flush
    }
    fn write_atomic(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        atomic_write(path, bytes, self.flush())
    }
    fn flush_dir(&self, dir: &Path) -> Result<()> {
        if self.flush() { sync_dir(dir) } else { Ok(()) }
    }
    fn flush_file(&self, file: &File, path: &Path) -> Result<()> {
        if self.flush() {
            file.sync_all().map_err(io_err(path))
        } else {
            Ok(())
        }
    }

    fn slug(&self, lib: &LibraryId) -> Result<Slug> {
        self.libs
            .read()
            .unwrap()
            .get(lib)
            .cloned()
            .ok_or_else(|| StoreError::UnknownLibrary(lib.to_string()))
    }
    fn originals(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.root.join("originals").join(self.slug(lib)?.as_str()))
    }
    fn meta(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.root.join("meta").join(self.slug(lib)?.as_str()))
    }

    /// `derived/<slug>/<kind>/<first two hex digits>/<hash>`.
    fn derived_path(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<PathBuf> {
        let valid = (1..=32).contains(&kind.len())
            && kind
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return Err(StoreError::BadKey(kind.to_owned()));
        }
        let hash = of.as_str();
        Ok(self
            .derived_root
            .join(self.slug(lib)?.as_str())
            .join(kind)
            .join(&hash[..2])
            .join(hash))
    }

    pub(crate) fn blob_path(&self, lib: &LibraryId, loc: &Locator) -> Result<PathBuf> {
        let rel = loc
            .as_str()
            .strip_prefix(LOCATOR_PREFIX)
            .ok_or_else(|| StoreError::BadKey(loc.to_string()))?;
        if rel.split('/').any(|part| part.starts_with('.')) {
            return Err(StoreError::BadKey(loc.to_string()));
        }
        safe_join(&self.originals(lib)?, rel)
    }

    pub(crate) fn sidecar_path(&self, lib: &LibraryId, key: &SidecarKey) -> Result<PathBuf> {
        if !key.as_str().ends_with(".json") || key.as_str().split('/').any(|part| part.starts_with('.')) {
            return Err(StoreError::BadKey(key.to_string()));
        }
        safe_join(&self.meta(lib)?.join("assets"), key.as_str())
    }

    fn doc_path(&self, scope: &DocScope, name: &str) -> Result<PathBuf> {
        match scope {
            DocScope::Instance => safe_join(&self.root, name),
            DocScope::Library(lib) => safe_join(&self.meta(lib)?, name),
            DocScope::System => safe_join(&self.root.join("meta").join("system"), name),
        }
    }

    fn mark_dirty(&self, lib_root: &Path, dir: &Path) {
        let mut dirty = self.dirty.lock().unwrap();
        // The directory itself and every ancestor up to the library root:
        // a freshly created `2019/06` needs `2019` and the root flushed too.
        let mut cur = Some(dir);
        while let Some(d) = cur {
            dirty.insert(d.to_owned());
            if d == lib_root {
                break;
            }
            cur = d.parent();
        }
    }

    /// The uploads of every library known now; `is_external` names the ones
    /// whose originals are not ours.
    pub(crate) fn upload_area(&self, is_external: impl Fn(&LibraryId) -> bool) -> UploadArea {
        let libs = self
            .libs
            .read()
            .unwrap()
            .iter()
            .map(|(lib, slug)| {
                let root = (!is_external(lib)).then(|| self.root.join("originals").join(slug.as_str()));
                (lib.clone(), root)
            })
            .collect();
        UploadArea::new(libs, STAGING, self.flush())
    }

    /// A complete upload as a staged file: the path is the upload's own bytes.
    pub(crate) fn stage_upload(&self, lib: &LibraryId, id: &UploadId) -> Result<Staged> {
        let path = self.originals(lib)?.join(STAGING).join(format!("{UPLOAD_PREFIX}{id}.upload"));
        let len = fs::metadata(&path).map_err(io_err(&path))?.len();
        let hash = hash_file(&path)?;
        Ok(Staged { path, hash, len })
    }

    /// The locator of an original with this content, see `Stores::find_original`.
    pub(crate) fn find_original(&self, lib: &LibraryId, hash: &ContentHash, near: Option<&Locator>) -> Result<Option<Locator>> {
        let needle = format!("-{}", &hash.as_str()[..8]);
        for loc in self.list(lib)? {
            let loc = loc?;
            let name = loc.as_str().rsplit('/').next().unwrap_or("");
            if name.contains(&needle) && hash_file(&self.blob_path(lib, &loc)?)? == *hash {
                return Ok(Some(loc));
            }
        }
        let Some(near) = near else { return Ok(None) };
        let rel = near
            .as_str()
            .strip_prefix(LOCATOR_PREFIX)
            .ok_or_else(|| StoreError::BadKey(near.to_string()))?;
        let (dir_rel, file) = rel.rsplit_once('/').unwrap_or(("", rel));
        let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
        let root = self.originals(lib)?;
        let dir = if dir_rel.is_empty() {
            root.clone()
        } else {
            safe_join(&root, dir_rel)?
        };
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_err(&dir))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !name.starts_with('.') && name.starts_with(stem) && entry.file_type().map_err(io_err(&dir))?.is_file() {
                names.push(name.to_owned());
            }
        }
        names.sort();
        for name in names {
            let path = dir.join(&name);
            if hash_file(&path)? == *hash {
                let rel = if dir_rel.is_empty() {
                    name
                } else {
                    format!("{dir_rel}/{name}")
                };
                return Ok(Some(Locator::from_raw(format!("{LOCATOR_PREFIX}{rel}"))));
            }
        }
        Ok(None)
    }

    /// Relative paths to try for a new blob, shortest name first.
    fn candidates(staged: &Staged, name: &NameHint) -> Result<Vec<String>> {
        let hash = staged.hash.as_str();
        let lengths = [8usize, 12, 16, 24, 32, 64];
        if let Some(primary) = &name.stem_of {
            let rel = primary
                .as_str()
                .strip_prefix(LOCATOR_PREFIX)
                .ok_or_else(|| StoreError::BadKey(primary.to_string()))?;
            let stem = match rel.rsplit_once('.') {
                Some((stem, ext)) if !ext.contains('/') => stem,
                _ => rel,
            };
            let mut out = vec![format!("{stem}.{}", name.ext)];
            out.extend(lengths.iter().map(|n| format!("{stem}-{}.{}", &hash[..*n], name.ext)));
            return Ok(out);
        }
        Ok(match name.captured {
            Some(t) => lengths
                .iter()
                .map(|n| {
                    format!(
                        "{:04}/{:02}/{:04}{:02}{:02}-{:02}{:02}{:02}-{}.{}",
                        t.year(),
                        t.month(),
                        t.year(),
                        t.month(),
                        t.day(),
                        t.hour(),
                        t.minute(),
                        t.second(),
                        &hash[..*n],
                        name.ext
                    )
                })
                .collect(),
            None => lengths[1..]
                .iter()
                .map(|n| format!("undated/{}.{}", &hash[..*n], name.ext))
                .collect(),
        })
    }

    /// Move `from` to `to` without replacing an existing file.
    /// Returns `false` if `to` already exists.
    fn link_no_replace(from: &Path, to: &Path) -> Result<bool> {
        match fs::hard_link(from, to) {
            Ok(()) => {
                fs::remove_file(from).map_err(io_err(from))?;
                Ok(true)
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            Err(_) => {
                // File systems without hard links (exFAT, some network
                // shares). There is a single writer, so check-then-rename is
                // not racing anyone.
                if to.symlink_metadata().is_ok() {
                    return Ok(false);
                }
                fs::rename(from, to).map_err(io_err(to))?;
                Ok(true)
            }
        }
    }

    // ---- journal internals -------------------------------------------------

    /// How this store flushes, and the fence it writes behind: for a second
    /// store on the same data directory.
    pub(crate) fn writing(&self) -> (Durability, Fence) {
        (self.durability, self.fence.clone())
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// The names of the sealed segments, and the name and the whole records of
    /// the current one. A sealed segment never changes any more.
    pub(crate) fn journal_files(&self, lib: &LibraryId) -> Result<JournalFiles> {
        let mut segments = self.segments(lib)?;
        let Some(last) = segments.pop() else {
            return Ok(JournalFiles::default());
        };
        let path = self.journal_dir(lib)?.join(&last.name);
        let mut data = fs::read(&path).map_err(io_err(&path))?;
        let (_, _, torn) = self.split_segment(lib, &last, &data)?;
        data.truncate(data.len() - torn);
        Ok(JournalFiles {
            sealed: segments.into_iter().map(|s| s.name).collect(),
            current: Some((last.name, data)),
        })
    }

    fn journal_dir(&self, lib: &LibraryId) -> Result<PathBuf> {
        Ok(self.meta(lib)?.join("journal"))
    }

    fn damaged(&self, lib: &LibraryId, detail: impl Into<String>) -> StoreError {
        StoreError::Journal {
            library: lib.to_string(),
            detail: detail.into(),
        }
    }

    fn segments(&self, lib: &LibraryId) -> Result<Vec<SegmentInfo>> {
        let dir = self.journal_dir(lib)?;
        let mut out = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        for entry in entries {
            let entry = entry.map_err(io_err(&dir))?;
            if let Some(name) = entry.file_name().to_str()
                && let Some(first_seq) = parse_segment_file_name(name)
            {
                out.push(SegmentInfo {
                    name: name.to_owned(),
                    first_seq,
                });
            }
        }
        out.sort_by_key(|s| s.first_seq);
        Ok(out)
    }

    /// Split a segment file into its header and complete record lines.
    /// `torn` is the number of trailing bytes that do not form a complete,
    /// well-formed line.
    fn split_segment<'a>(
        &self,
        lib: &LibraryId,
        seg: &SegmentInfo,
        data: &'a [u8],
    ) -> Result<(SegmentHeader, Vec<&'a [u8]>, usize)> {
        let mut lines: Vec<&[u8]> = Vec::new();
        let mut start = 0;
        while let Some(pos) = data[start..].iter().position(|b| *b == b'\n') {
            lines.push(&data[start..start + pos]);
            start += pos + 1;
        }
        let mut torn = data.len() - start;
        if lines.is_empty() {
            return Err(self.damaged(lib, format!("{} has no header line", seg.name)));
        }
        let header = SegmentHeader::parse(lines[0]).map_err(|e| self.damaged(lib, format!("{}: bad header: {e}", seg.name)))?;
        if header.first_seq != seg.first_seq {
            return Err(self.damaged(
                lib,
                format!("{} claims first_seq {} in its header", seg.name, header.first_seq),
            ));
        }
        let mut records = lines.split_off(1);
        // A last line that ends in a newline but is not JSON is also a torn
        // write: the newline can reach the disk before the bytes preceding it.
        if torn == 0
            && let Some(last) = records.last()
            && serde_json::from_slice::<serde_json::Value>(last).is_err()
        {
            torn = last.len() + 1;
            records.pop();
        }
        Ok((header, records, torn))
    }

    fn load_tail(&self, lib: &LibraryId) -> Result<Option<Tail>> {
        let segments = self.segments(lib)?;
        let Some(last) = segments.last() else { return Ok(None) };
        let path = self.journal_dir(lib)?.join(&last.name);
        let data = fs::read(&path).map_err(io_err(&path))?;
        let (_, records, torn) = self.split_segment(lib, last, &data)?;
        if torn != 0 {
            return Err(self.damaged(lib, format!("{} ends in a torn record; run recovery first", last.name)));
        }
        Ok(Some(Tail {
            path,
            first_seq: last.first_seq,
            records: records.len() as u64,
            bytes: data.len() as u64,
        }))
    }

    /// The cached tail, loading it (and creating the first segment) on demand.
    fn tail<'a>(&self, cache: &'a mut HashMap<LibraryId, Tail>, lib: &LibraryId, create: bool) -> Result<Option<&'a mut Tail>> {
        if !cache.contains_key(lib) {
            let tail = match self.load_tail(lib)? {
                Some(t) => t,
                None if create => {
                    let path = self.journal_dir(lib)?.join(segment_file_name(1));
                    let header = SegmentHeader::new(1, None).to_line();
                    self.write_atomic(&path, &header)?;
                    Tail {
                        path,
                        first_seq: 1,
                        records: 0,
                        bytes: header.len() as u64,
                    }
                }
                None => return Ok(None),
            };
            cache.insert(lib.clone(), tail);
        }
        Ok(cache.get_mut(lib))
    }
}

/// Copies `src` into a new file of this staging folder, hashing as it goes. Nothing is left when
/// reading or writing fails.
pub(crate) fn stage_in(dir: &Path, src: &mut dyn Read) -> Result<Staged> {
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    let path = dir.join(unique_name("s-"));
    let mut file = File::create_new(&path).map_err(io_err(&path))?;
    let mut hasher = blake3::Hasher::new();
    let mut len = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    let copied = (|| -> std::io::Result<()> {
        loop {
            let n = match src.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
            len += n as u64;
        }
    })();
    if let Err(e) = copied {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(io_err(&path)(e));
    }
    Ok(Staged {
        path,
        hash: ContentHash::from_bytes(hasher.finalize().as_bytes()),
        len,
    })
}

impl BlobStore for PlainStore {
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged> {
        self.fence.check()?;
        stage_in(&self.originals(lib)?.join(STAGING), src)
    }

    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>> {
        Ok(Box::new(File::open(&staged.path).map_err(io_err(&staged.path))?))
    }

    fn sync_staged(&self, staged: &[&Staged]) -> Result<()> {
        for s in staged {
            // Opened for writing: Windows refuses to flush a read-only handle.
            let file = OpenOptions::new().write(true).open(&s.path).map_err(io_err(&s.path))?;
            self.flush_file(&file, &s.path)?;
        }
        Ok(())
    }

    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed> {
        self.fence.check()?;
        let root = self.originals(lib)?;
        for rel in Self::candidates(&staged, name)? {
            let dest = safe_join(&root, &rel)?;
            let dir = dest.parent().expect("candidate has a directory");
            fs::create_dir_all(dir).map_err(io_err(dir))?;
            let locator = Locator::from_raw(format!("{LOCATOR_PREFIX}{rel}"));
            if Self::link_no_replace(&staged.path, &dest)? {
                self.mark_dirty(&root, dir);
                return Ok(Committed {
                    locator,
                    already_present: false,
                });
            }
            // Contents are flushed before they are renamed into place, so a
            // file at a final path is complete: comparing hashes is sound.
            if hash_file(&dest)? == staged.hash {
                return Ok(Committed {
                    locator,
                    already_present: true,
                });
            }
        }
        Err(StoreError::Other(format!("no free name for blob {}", staged.hash)))
    }

    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        let root = self.originals(lib)?;
        let dest = self.blob_path(lib, loc)?;
        let dir = dest.parent().expect("blob path has a directory");
        fs::create_dir_all(dir).map_err(io_err(dir))?;
        fs::rename(&staged.path, &dest).map_err(io_err(&dest))?;
        self.mark_dirty(&root, dir);
        Ok(())
    }

    fn discard(&self, staged: Staged) -> Result<()> {
        drop(staged);
        Ok(())
    }

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>> {
        let path = self.blob_path(lib, loc)?;
        Ok(Box::new(File::open(&path).map_err(io_err(&path))?))
    }

    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>> {
        let path = self.blob_path(lib, loc)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => Ok(Some(BlobStat { len: m.len() })),
            Ok(_) => Ok(None),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(&path)(e)),
        }
    }

    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()> {
        self.fence.check()?;
        let path = self.blob_path(lib, loc)?;
        if remove_optional(&path)? {
            self.mark_dirty(&self.originals(lib)?, path.parent().expect("blob path has a directory"));
        }
        Ok(())
    }

    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>> {
        let root = self.originals(lib)?;
        let walker = walkdir::WalkDir::new(&root)
            .min_depth(1)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !hidden(e.file_name()));
        let iter = walker.filter_map(move |entry| {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    let path = e.path().unwrap_or(&root).to_owned();
                    return Some(Err(StoreError::Io { path, source: e.into() }));
                }
            };
            if !entry.file_type().is_file() {
                return None;
            }
            let rel = entry.path().strip_prefix(&root).expect("walked below root");
            let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
            Some(match parts {
                Some(parts) => Ok(Locator::from_raw(format!("{LOCATOR_PREFIX}{}", parts.join("/")))),
                None => Err(StoreError::Other(format!(
                    "non-UTF-8 file name under originals: {}",
                    entry.path().display()
                ))),
            })
        });
        Ok(Box::new(iter))
    }

    fn sync_dirs(&self, lib: &LibraryId) -> Result<()> {
        let root = self.originals(lib)?;
        let mine: Vec<PathBuf> = {
            let mut dirty = self.dirty.lock().unwrap();
            let mine: Vec<PathBuf> = dirty.iter().filter(|d| d.starts_with(&root)).cloned().collect();
            for d in &mine {
                dirty.remove(d);
            }
            mine
        };
        // Deepest first, so a parent is flushed after the children it names.
        for dir in mine.iter().rev() {
            match self.flush_dir(dir) {
                Ok(()) => {}
                Err(StoreError::Io { source, .. }) if source.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn clear_staging(&self, lib: &LibraryId) -> Result<()> {
        self.fence.check()?;
        let dir = self.originals(lib)?.join(STAGING);
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        for entry in entries {
            let entry = entry.map_err(io_err(&dir))?;
            let path = entry.path();
            // An upload still arriving (or finished and waiting) survives a restart.
            let is_upload = entry.file_name().to_str().is_some_and(|n| n.starts_with(UPLOAD_PREFIX))
                && entry.file_type().map_err(io_err(&path))?.is_file();
            if !is_upload {
                remove_optional(&path)?;
            }
        }
        Ok(())
    }

    fn capabilities(&self, _lib: &LibraryId) -> Capabilities {
        Capabilities {
            writable: true,
            deletable: true,
        }
    }
}

impl MetaStore for PlainStore {
    fn sidecar_key(&self, primary: &Locator, asset: &AssetId) -> SidecarKey {
        if primary.as_str().starts_with(EXTERNAL_LOCATOR_PREFIX) {
            return SidecarKey::from_raw(format!("by-id/{asset}.json"));
        }
        // Mirror of the primary blob's path, full file name included: two
        // blobs that differ only in extension must not share a sidecar.
        let rel = primary.as_str().strip_prefix(LOCATOR_PREFIX).unwrap_or(primary.as_str());
        SidecarKey::from_raw(format!("{rel}.json"))
    }

    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()> {
        self.fence.check()?;
        self.write_atomic(&self.sidecar_path(lib, key)?, bytes)
    }

    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>> {
        read_optional(&self.sidecar_path(lib, key)?)
    }

    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()> {
        self.fence.check()?;
        let path = self.sidecar_path(lib, key)?;
        if remove_optional(&path)? {
            self.flush_dir(path.parent().expect("sidecar has a directory"))?;
        }
        Ok(())
    }

    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>> {
        let root = self.meta(lib)?.join("assets");
        if !root.exists() {
            return Ok(Box::new(std::iter::empty()));
        }
        let walker = walkdir::WalkDir::new(&root)
            .min_depth(1)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| !hidden(e.file_name()));
        let iter = walker.filter_map(move |entry| {
            let entry = match entry {
                Ok(e) => e,
                Err(e) => {
                    let path = e.path().unwrap_or(&root).to_owned();
                    return Some(Err(StoreError::Io { path, source: e.into() }));
                }
            };
            if !entry.file_type().is_file() || entry.path().extension().is_none_or(|e| e != "json") {
                return None;
            }
            let rel = entry.path().strip_prefix(&root).expect("walked below root");
            let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
            parts.map(|p| Ok(SidecarKey::from_raw(p.join("/"))))
        });
        Ok(Box::new(iter))
    }

    fn journal_recover(&self, lib: &LibraryId) -> Result<u64> {
        self.fence.check()?;
        let mut cache = self.journal.lock().unwrap();
        cache.remove(lib);
        // Temporary files of interrupted atomic writes, anywhere under meta/.
        let meta = self.meta(lib)?;
        for entry in walkdir::WalkDir::new(&meta).into_iter().filter_map(|e| e.ok()) {
            if entry.file_type().is_file() && entry.file_name().to_str().is_some_and(|n| n.starts_with(TMP_PREFIX)) {
                remove_optional(entry.path())?;
            }
        }
        let segments = self.segments(lib)?;
        let Some(last) = segments.last() else { return Ok(0) };
        let path = self.journal_dir(lib)?.join(&last.name);
        let data = fs::read(&path).map_err(io_err(&path))?;
        let (_, _, torn) = self.split_segment(lib, last, &data)?;
        if torn != 0 {
            let f = OpenOptions::new().write(true).open(&path).map_err(io_err(&path))?;
            f.set_len((data.len() - torn) as u64).map_err(io_err(&path))?;
            self.flush_file(&f, &path)?;
        }
        Ok(torn as u64)
    }

    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo> {
        let segments = self.segments(lib)?;
        let Some(last) = segments.last() else {
            return Ok(JournalInfo::default());
        };
        let path = self.journal_dir(lib)?.join(&last.name);
        let data = fs::read(&path).map_err(io_err(&path))?;
        let (_, records, torn) = self.split_segment(lib, last, &data)?;
        Ok(JournalInfo {
            last_seq: last.first_seq + records.len() as u64 - 1,
            tail_records: records.len() as u64,
            tail_bytes: (data.len() - torn) as u64,
            segments,
        })
    }

    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64> {
        self.fence.check()?;
        let mut cache = self.journal.lock().unwrap();
        let tail = self.tail(&mut cache, lib, true)?.expect("created on demand");
        if records.is_empty() {
            return Ok(tail.last_seq());
        }
        let mut buf = Vec::with_capacity(records.iter().map(|r| r.len() + 1).sum());
        for r in records {
            if r.contains(&b'\n') || r.is_empty() {
                return Err(StoreError::Other("a journal record must be one non-empty line".into()));
            }
            buf.extend_from_slice(r);
            buf.push(b'\n');
        }
        let mut f = OpenOptions::new().append(true).open(&tail.path).map_err(io_err(&tail.path))?;
        let written = f
            .write_all(&buf)
            .map_err(io_err(&tail.path))
            .and_then(|()| self.flush_file(&f, &tail.path));
        if let Err(e) = written {
            // The file may now hold part of the batch; forget the cached
            // position so the next writer re-reads (and recovery truncates).
            cache.remove(lib);
            return Err(e);
        }
        tail.records += records.len() as u64;
        tail.bytes += buf.len() as u64;
        Ok(tail.last_seq())
    }

    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>> {
        let segments = self.segments(lib)?;
        let dir = self.journal_dir(lib)?;
        let lib = lib.clone();
        let count = segments.len();
        let mut expected_first: Option<u64> = None;
        let iter = segments
            .into_iter()
            .enumerate()
            .map(move |(i, seg)| -> Result<Vec<JournalEntry>> {
                let path = dir.join(&seg.name);
                let data = fs::read(&path).map_err(io_err(&path))?;
                let (_, records, torn) = self.split_segment(&lib, &seg, &data)?;
                if torn != 0 && i + 1 != count {
                    return Err(self.damaged(&lib, format!("sealed segment {} ends in a torn record", seg.name)));
                }
                if let Some(expected) = expected_first
                    && expected != seg.first_seq
                {
                    return Err(self.damaged(
                        &lib,
                        format!(
                            "{} starts at seq {} but the previous segment ends at {}",
                            seg.name,
                            seg.first_seq,
                            expected - 1
                        ),
                    ));
                }
                expected_first = Some(seg.first_seq + records.len() as u64);
                Ok(records
                    .into_iter()
                    .enumerate()
                    .map(|(n, line)| JournalEntry {
                        seq: seg.first_seq + n as u64,
                        bytes: line.to_vec(),
                    })
                    .filter(|e| e.seq >= from_seq)
                    .collect())
            })
            .flat_map(|segment| match segment {
                Ok(entries) => entries.into_iter().map(Ok).collect::<Vec<_>>(),
                Err(e) => vec![Err(e)],
            });
        Ok(Box::new(iter))
    }

    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()> {
        self.fence.check()?;
        let mut cache = self.journal.lock().unwrap();
        let Some(tail) = self.tail(&mut cache, lib, false)? else {
            return Ok(());
        };
        if tail.records == 0 {
            return Ok(());
        }
        let name = tail
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("segment name")
            .to_owned();
        let prev = PrevSegment {
            name,
            records: tail.records,
            last_seq: tail.last_seq(),
            blake3: hash_file(&tail.path)?.to_string(),
        };
        let first_seq = tail.last_seq() + 1;
        let path = tail.path.with_file_name(segment_file_name(first_seq));
        let header = SegmentHeader::new(first_seq, Some(prev)).to_line();
        self.write_atomic(&path, &header)?;
        *tail = Tail {
            path,
            first_seq,
            records: 0,
            bytes: header.len() as u64,
        };
        Ok(())
    }

    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()> {
        self.fence.check()?;
        let path = self.doc_path(scope, name)?;
        // It may hold the password of the backup.
        if *scope == DocScope::Instance && name == BACKUP_DOC {
            return atomic_write_private(&path, bytes, self.flush());
        }
        self.write_atomic(&path, bytes)
    }

    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>> {
        read_optional(&self.doc_path(scope, name)?)
    }

    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()> {
        self.fence.check()?;
        let path = self.doc_path(scope, name)?;
        if remove_optional(&path)? {
            self.flush_dir(path.parent().expect("doc has a directory"))?;
        }
        Ok(())
    }

    fn list_docs(&self, scope: &DocScope, folder: &str) -> Result<Vec<String>> {
        let dir = self.doc_path(scope, folder)?;
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(&dir)(e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_err(&dir))?;
            let file_type = entry.file_type().map_err(io_err(&dir))?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') || !file_type.is_file() {
                continue;
            }
            names.push(format!("{folder}/{name}"));
        }
        names.sort();
        Ok(names)
    }
}

impl crate::VectorStore for PlainStore {
    fn vectors(&self, lib: &LibraryId, space: &crate::VectorSpace) -> Result<std::sync::Arc<crate::VectorTable>> {
        let root = self.derived_root.join(self.slug(lib)?.as_str());
        self.vector_tables.get(&root, lib, space)
    }

    fn vector_spaces(&self, lib: &LibraryId) -> Result<Vec<String>> {
        crate::vectors::Tables::identities(&self.derived_root.join(self.slug(lib)?.as_str()))
    }

    fn remove_vector_space(&self, lib: &LibraryId, identity: &str) -> Result<bool> {
        let root = self.derived_root.join(self.slug(lib)?.as_str());
        self.vector_tables.remove(&root, lib, identity)
    }
}

/// The folders in `dir` that are folders themselves: a symbolic link is never followed, and
/// anything else is left where it is. None when `dir` is not there.
fn folders(dir: &Path) -> Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(dir)(e)),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        if entry.file_type().map_err(io_err(dir))?.is_dir() {
            out.push(entry.path());
        }
    }
    Ok(out)
}

impl DerivedStore for PlainStore {
    fn put_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash, bytes: &[u8]) -> Result<()> {
        // Never flushed: losing a cache entry to a power cut costs nothing.
        atomic_write(&self.derived_path(lib, kind, of)?, bytes, false)
    }

    fn get_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<Option<Vec<u8>>> {
        read_optional(&self.derived_path(lib, kind, of)?)
    }

    fn has_derived(&self, lib: &LibraryId, kind: &str, of: &ContentHash) -> Result<bool> {
        let path = self.derived_path(lib, kind, of)?;
        path.try_exists().map_err(io_err(&path))
    }

    fn derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<Vec<(String, u64)>> {
        let root = self.derived_root.join(self.slug(lib)?.as_str());
        let mut kinds = Vec::new();
        for kind in folders(&root)? {
            let Some(name) = (kind.file_name().and_then(|n| n.to_str())).filter(|n| n.starts_with(prefix)) else {
                continue;
            };
            let mut entries = 0;
            for shard in folders(&kind)? {
                entries += fs::read_dir(&shard).map_err(io_err(&shard))?.count() as u64;
            }
            if entries > 0 {
                kinds.push((name.to_owned(), entries));
            }
        }
        Ok(kinds)
    }

    fn remove_derived(&self, lib: &LibraryId, of: &ContentHash) -> Result<u32> {
        let root = self.derived_root.join(self.slug(lib)?.as_str());
        let kinds = match fs::read_dir(&root) {
            Ok(kinds) => kinds,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(io_err(&root)(e)),
        };
        // What is at `path` itself: a symbolic link is never followed.
        let kind_of = |path: &Path| match fs::symlink_metadata(path) {
            Ok(meta) => Ok(Some(meta.file_type())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(io_err(path)(e)),
        };
        let hash = of.as_str();
        // The photo's search vectors go with it, also one appended while it is purged: the
        // caller's check after writing ends here too.
        let (mut removed, mut failed) = match self.vector_tables.kill_everywhere(&root, lib, of) {
            Ok(killed) => (killed, None),
            Err(e) => (0, Some(e)),
        };
        for kind in kinds {
            let dir = kind.map_err(io_err(&root))?.path().join(&hash[..2]);
            let one = || -> Result<bool> {
                for folder in [dir.parent().expect("a kind folder"), &dir] {
                    if !kind_of(folder)?.is_some_and(|t| t.is_dir()) {
                        return Ok(false);
                    }
                }
                let path = dir.join(hash);
                // Nothing is flushed: this is a cache.
                Ok(kind_of(&path)?.is_some_and(|t| t.is_file()) && remove_optional(&path)?)
            };
            match one() {
                Ok(gone) => removed += u32::from(gone),
                // One that cannot be removed does not keep the others.
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        failed.map_or(Ok(removed), Err)
    }

    fn remove_derived_kinds(&self, lib: &LibraryId, prefix: &str) -> Result<u32> {
        let root = self.derived_root.join(self.slug(lib)?.as_str());
        let mut removed = 0;
        for kind in folders(&root)? {
            if !kind
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix))
            {
                continue;
            }
            for shard in folders(&kind)? {
                for entry in fs::read_dir(&shard).map_err(io_err(&shard))? {
                    let entry = entry.map_err(io_err(&shard))?;
                    if entry.file_type().map_err(io_err(&shard))?.is_file() && remove_optional(&entry.path())? {
                        removed += 1;
                    }
                }
                // Left when something other than an entry is in it.
                let _ = fs::remove_dir(&shard);
            }
            let _ = fs::remove_dir(&kind);
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DocScope, MetaStore};
    use fotela_protocol::Timestamp;

    #[cfg(unix)]
    #[test]
    fn the_backup_document_is_readable_by_its_owner_only_also_after_it_was_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = PlainStore::open_with(dir.path(), Durability::Skip).unwrap();
        for bytes in [b"1", b"2"] {
            store.put_doc(&DocScope::Instance, "backup.json", bytes).unwrap();
            let mode = std::fs::metadata(dir.path().join("backup.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn listing_libraries_is_unaffected_by_the_system_directory() {
        let dir = tempfile::tempdir().unwrap();
        let store = PlainStore::open(dir.path()).unwrap();
        let doc = LibraryDoc {
            v: 1,
            library_id: LibraryId::from_u128(42),
            slug: Slug::parse("family").unwrap(),
            name: "Family".into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: None,
        };
        store.create_library(&doc).unwrap();
        let before = store.libraries().unwrap();
        store.put_doc(&DocScope::System, "accounts.json", b"{}").unwrap();
        assert!(dir.path().join("meta/system/accounts.json").is_file());
        assert_eq!(store.libraries().unwrap(), before);
        assert_eq!(before.len(), 1);
    }

    #[test]
    fn removing_derived_entries_leaves_another_library_alone() {
        use crate::DerivedStore;
        let dir = tempfile::tempdir().unwrap();
        let store = PlainStore::open(dir.path()).unwrap();
        let make = |n: u128, slug: &str| {
            let doc = LibraryDoc {
                v: 1,
                library_id: LibraryId::from_u128(n),
                slug: Slug::parse(slug).unwrap(),
                name: slug.into(),
                created_at: Timestamp::from_unix_seconds(0),
                external_root: None,
            };
            store.create_library(&doc).unwrap();
            doc.library_id
        };
        let one = make(1, "one");
        let two = make(2, "two");
        let hash = ContentHash::from_bytes(blake3::hash(b"a").as_bytes());
        store.put_derived(&one, "thumb256-v1", &hash, b"1").unwrap();
        store.put_derived(&two, "thumb256-v1", &hash, b"2").unwrap();
        assert_eq!(store.remove_derived(&one, &hash).unwrap(), 1);
        assert_eq!(store.get_derived(&one, "thumb256-v1", &hash).unwrap(), None);
        assert_eq!(
            store.get_derived(&two, "thumb256-v1", &hash).unwrap().as_deref(),
            Some(&b"2"[..])
        );
        let empty = make(3, "three");
        assert_eq!(store.remove_derived(&empty, &hash).unwrap(), 0, "no derived folder gives 0");
    }

    #[test]
    fn removing_the_kinds_of_a_prefix_takes_their_entries_and_leaves_other_kinds_and_libraries() {
        use crate::DerivedStore;
        let dir = tempfile::tempdir().unwrap();
        let store = PlainStore::open(dir.path()).unwrap();
        let mut libs = Vec::new();
        for (n, slug) in [(1, "one"), (2, "two")] {
            let doc = LibraryDoc {
                v: 1,
                library_id: LibraryId::from_u128(n),
                slug: Slug::parse(slug).unwrap(),
                name: slug.into(),
                created_at: Timestamp::from_unix_seconds(0),
                external_root: None,
            };
            store.create_library(&doc).unwrap();
            libs.push(doc.library_id);
        }
        let hashes: Vec<ContentHash> = [b"a", b"b"]
            .iter()
            .map(|b| ContentHash::from_bytes(blake3::hash(*b).as_bytes()))
            .collect();
        for lib in &libs {
            for hash in &hashes {
                for kind in ["faces-sface-00000000", "faces-edgeface-00000000", "thumb256-v1"] {
                    store.put_derived(lib, kind, hash, b"x").unwrap();
                }
            }
        }
        assert_eq!(store.remove_derived_kinds(&libs[0], "faces-").unwrap(), 4);
        assert!(!dir.path().join("derived/one/faces-sface-00000000").exists());
        for hash in &hashes {
            assert_eq!(store.get_derived(&libs[0], "faces-sface-00000000", hash).unwrap(), None);
            assert!(store.get_derived(&libs[0], "thumb256-v1", hash).unwrap().is_some());
            assert!(
                store
                    .get_derived(&libs[1], "faces-edgeface-00000000", hash)
                    .unwrap()
                    .is_some()
            );
        }
        assert_eq!(
            store.remove_derived_kinds(&libs[0], "faces-").unwrap(),
            0,
            "nothing left to remove"
        );
    }

    #[cfg(unix)]
    #[test]
    fn removing_derived_entries_never_goes_through_a_symbolic_link() {
        use crate::DerivedStore;
        let dir = tempfile::tempdir().unwrap();
        let store = PlainStore::open(dir.path()).unwrap();
        let doc = LibraryDoc {
            v: 1,
            library_id: LibraryId::from_u128(1),
            slug: Slug::parse("one").unwrap(),
            name: "one".into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: None,
        };
        store.create_library(&doc).unwrap();
        let hash = ContentHash::from_bytes(blake3::hash(b"a").as_bytes());
        let outside = dir.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join(hash.as_str()), b"mine").unwrap();
        let kind = dir.path().join("derived/one/thumb256-v1");
        fs::create_dir_all(&kind).unwrap();
        std::os::unix::fs::symlink(&outside, kind.join(&hash.as_str()[..2])).unwrap();
        assert_eq!(store.remove_derived(&doc.library_id, &hash).unwrap(), 0);
        assert!(outside.join(hash.as_str()).exists());
        std::os::unix::fs::symlink(&outside, dir.path().join("derived/one/faces-linked")).unwrap();
        assert_eq!(store.remove_derived_kinds(&doc.library_id, "").unwrap(), 0);
        assert!(outside.join(hash.as_str()).exists());
    }

    /// Every file and folder under `root`, with the bytes of each file.
    fn tree(root: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        let mut out = Vec::new();
        let mut todo = vec![root.to_owned()];
        while let Some(dir) = todo.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = path.strip_prefix(root).unwrap().to_owned();
                if path.is_dir() {
                    out.push((rel, None));
                    todo.push(path);
                } else {
                    out.push((rel, Some(fs::read(&path).unwrap())));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn a_lost_lease_refuses_every_truth_writing_method_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let fence = Fence::new();
        let store = PlainStore::open_with(dir.path(), Durability::Skip)
            .unwrap()
            .with_fence(fence.clone());
        let lib = LibraryId::from_u128(42);
        let doc = LibraryDoc {
            v: 1,
            library_id: lib.clone(),
            slug: Slug::parse("family").unwrap(),
            name: "Family".into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: None,
        };
        store.create_library(&doc).unwrap();
        let staged = store.stage(&lib, &mut &b"one picture"[..]).unwrap();
        store.sync_staged(&[&staged]).unwrap();
        let hint = NameHint {
            captured: None,
            ext: "jpg",
            stem_of: None,
            purged: 0,
        };
        let loc = store.commit(&lib, staged, &hint).unwrap().locator;
        let asset = AssetId::from_u128(7);
        let key = store.sidecar_key(&loc, &asset);
        store.put_sidecar(&lib, &key, b"{}").unwrap();
        store.journal_append(&lib, &[b"{\"seq\":1}".to_vec()]).unwrap();
        store.put_doc(&DocScope::Instance, "config.toml", b"# x").unwrap();
        let before = tree(dir.path());

        fence.lose();
        let refused = |what: &str, r: Result<()>| match r {
            Err(StoreError::Fenced(text)) => assert_eq!(text, crate::LEASE_LOST, "{what}"),
            other => panic!("{what} was not refused: {other:?}"),
        };
        let other = LibraryDoc {
            library_id: LibraryId::from_u128(43),
            slug: Slug::parse("trips").unwrap(),
            ..doc.clone()
        };
        // BlobStore. `open_staged`, `sync_staged` and `discard` take a staged
        // file, which only `stage` makes; `stage` refuses, so none exists.
        refused("stage", store.stage(&lib, &mut &b"another"[..]).map(drop));
        refused("delete", store.delete(&lib, &loc));
        refused("clear_staging", store.clear_staging(&lib));
        // `commit` and `restore` take the staged file by value and are
        // checked before they use it: make one with the fence open, close
        // the fence, and hand it over.
        let gate = Fence::new();
        let second = PlainStore::open_with(dir.path(), Durability::Skip)
            .unwrap()
            .with_fence(gate.clone());
        let staged = second.stage(&lib, &mut &b"another"[..]).unwrap();
        let staged_too = second.stage(&lib, &mut &b"and another"[..]).unwrap();
        gate.lose();
        refused("commit", second.commit(&lib, staged, &hint).map(drop));
        refused("restore", second.restore(&lib, staged_too, &loc));
        // (Dropping a refused staged file removes it, as always.)
        assert_eq!(
            tree(dir.path()),
            before,
            "only the staged files of the second store came and went"
        );
        // MetaStore.
        refused("put_sidecar", store.put_sidecar(&lib, &key, b"{\"x\":1}"));
        refused("delete_sidecar", store.delete_sidecar(&lib, &key));
        refused("journal_recover", store.journal_recover(&lib).map(drop));
        refused("journal_append", store.journal_append(&lib, &[b"{}".to_vec()]).map(drop));
        refused("journal_seal_segment", store.journal_seal_segment(&lib));
        refused("put_doc", store.put_doc(&DocScope::Instance, "config.toml", b"# y"));
        refused("delete_doc", store.delete_doc(&DocScope::Instance, "config.toml"));
        // Not in either trait, but writes under the data root.
        refused("create_library", store.create_library(&other));

        // Read-only: these still answer.
        assert!(store.open(&lib, &loc).is_ok());
        assert!(store.stat(&lib, &loc).unwrap().is_some());
        assert_eq!(store.list(&lib).unwrap().count(), 1);
        store.sync_dirs(&lib).unwrap();
        assert!(store.capabilities(&lib).writable);
        assert_eq!(store.get_sidecar(&lib, &key).unwrap().as_deref(), Some(&b"{}"[..]));
        assert_eq!(store.list_sidecars(&lib).unwrap().count(), 1);
        assert_eq!(store.journal_info(&lib).unwrap().last_seq, 1);
        assert_eq!(store.journal_read(&lib, 1).unwrap().count(), 1);
        assert!(store.get_doc(&DocScope::Instance, "config.toml").unwrap().is_some());

        assert_eq!(tree(dir.path()), before);
    }
}
