//! Uploads that are still arriving: bytes and state in a library's staging
//! folder (`u-<id>.upload` and `u-<id>.json`). State, not truth: nothing here
//! is read by anything but the upload routes and the sweep.

use crate::fsutil::{atomic_write, create_dirs, io_err, read_optional, remove_optional, sync_dir};
use crate::plain::stage_in;
use crate::{Result, Staged, StoreError};
use fotela_protocol::{ContentHash, LibraryId};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Staging files of an upload start with this; import's own start with `s-`.
pub const UPLOAD_PREFIX: &str = "u-";
const BYTES_EXT: &str = ".upload";
const STATE_EXT: &str = ".json";

/// 32 lower-case hexadecimal characters: 128 random bits drawn by the caller.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UploadId(String);

impl UploadId {
    pub fn from_bytes(bytes: &[u8; 16]) -> Self {
        let mut s = String::with_capacity(32);
        for b in bytes {
            s.push_str(&format!("{b:02x}"));
        }
        Self(s)
    }

    /// Exactly 32 of `[0-9a-f]`, else `None`.
    pub fn parse(s: &str) -> Option<Self> {
        let ok = s.len() == 32 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
        ok.then(|| Self(s.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for UploadId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// That an upload came through a collect link: which link, which guest (32
/// lower-case hex characters, a hash of the guest's secret) and the name the
/// guest gave. Never the link's token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestMark {
    pub link_id: String,
    pub guest_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadState {
    /// The account that created it, as its id string; `None` when it was
    /// created without an account.
    pub owner: Option<String>,
    /// The file's name as the client gave it (used as the original name).
    pub name: String,
    /// The whole file's length, when the client has said it.
    pub length: Option<u64>,
    /// The content hash the client stated, if any.
    pub stated_hash: Option<ContentHash>,
    /// A Live Photo group key and its part count (1 without a group, 2 with one).
    pub group: Option<String>,
    pub parts: u8,
    /// Unix milliseconds.
    pub created_ms: i64,
    pub updated_ms: i64,
    /// Bytes known to be on stable storage; what a client is told it may continue from.
    pub offset: u64,
    /// The last byte has arrived.
    pub complete: bool,
    /// The whole file's content hash, filled in once it is complete.
    pub hash: Option<ContentHash>,
    /// Set when the upload belongs to a guest of a collect link.
    pub guest: Option<GuestMark>,
}

fn bad(what: &str) -> StoreError {
    StoreError::Other(format!("upload state: {what}"))
}

fn field<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Result<&'a Value> {
    obj.get(key).ok_or_else(|| bad(&format!("missing {key}")))
}

fn opt_string(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<String>> {
    match field(obj, key)? {
        Value::Null => Ok(None),
        Value::String(s) => Ok(Some(s.clone())),
        _ => Err(bad(&format!("{key} is not a string"))),
    }
}

fn opt_hash(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Option<ContentHash>> {
    match opt_string(obj, key)? {
        None => Ok(None),
        Some(s) => ContentHash::parse(&s)
            .map(Some)
            .map_err(|_| bad(&format!("{key} is not a hash"))),
    }
}

fn number_u64(obj: &serde_json::Map<String, Value>, key: &str) -> Result<u64> {
    field(obj, key)?
        .as_u64()
        .ok_or_else(|| bad(&format!("{key} is not a number")))
}

impl UploadState {
    pub fn to_bytes(&self) -> Vec<u8> {
        let value = json!({
            "v": 1,
            "owner": self.owner,
            "name": self.name,
            "length": self.length,
            "stated_hash": self.stated_hash.as_ref().map(|h| h.as_str()),
            "group": self.group,
            "parts": self.parts,
            "created_ms": self.created_ms,
            "updated_ms": self.updated_ms,
            "offset": self.offset,
            "complete": self.complete,
            "hash": self.hash.as_ref().map(|h| h.as_str()),
        });
        let mut value = value;
        // Only a guest's upload has the key: an account's state is as it always was.
        if let Some(guest) = &self.guest {
            value["guest"] = json!({
                "link_id": guest.link_id,
                "guest_id": guest.guest_id,
                "name": guest.name,
            });
        }
        let mut out = serde_json::to_vec(&value).expect("upload state serialises");
        out.push(b'\n');
        out
    }

    /// `StoreError::Other` on anything wrong.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes).map_err(|e| bad(&e.to_string()))?;
        let obj = value.as_object().ok_or_else(|| bad("not an object"))?;
        if field(obj, "v")?.as_u64() != Some(1) {
            return Err(bad("unsupported version"));
        }
        let length = match field(obj, "length")? {
            Value::Null => None,
            v => Some(v.as_u64().ok_or_else(|| bad("length is not a number"))?),
        };
        let parts = u8::try_from(number_u64(obj, "parts")?).map_err(|_| bad("parts is too large"))?;
        let i64_of = |key: &str| {
            field(obj, key)?
                .as_i64()
                .ok_or_else(|| bad(&format!("{key} is not a number")))
        };
        let complete = field(obj, "complete")?
            .as_bool()
            .ok_or_else(|| bad("complete is not a boolean"))?;
        let guest = match obj.get("guest") {
            None => None,
            Some(v) => {
                let g = v.as_object().ok_or_else(|| bad("guest is not an object"))?;
                let text = |key: &str| match g.get(key) {
                    Some(Value::String(s)) => Ok(s.clone()),
                    _ => Err(bad(&format!("guest {key} is not a string"))),
                };
                Some(GuestMark {
                    link_id: text("link_id")?,
                    guest_id: text("guest_id")?,
                    name: text("name")?,
                })
            }
        };
        Ok(Self {
            owner: opt_string(obj, "owner")?,
            name: opt_string(obj, "name")?.ok_or_else(|| bad("name is null"))?,
            length,
            stated_hash: opt_hash(obj, "stated_hash")?,
            group: opt_string(obj, "group")?,
            parts,
            created_ms: i64_of("created_ms")?,
            updated_ms: i64_of("updated_ms")?,
            offset: number_u64(obj, "offset")?,
            complete,
            hash: opt_hash(obj, "hash")?,
            guest,
        })
    }
}

/// Writing the bytes of one upload.
pub trait UploadWrite: Write + Send {
    /// Flush what was written to stable storage (unless the store skips
    /// flushing) and return the file's length.
    fn sync(&mut self) -> Result<u64>;
}

struct FileWriter {
    file: File,
    path: PathBuf,
    flush: bool,
}

impl Write for FileWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.file.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

impl UploadWrite for FileWriter {
    fn sync(&mut self) -> Result<u64> {
        if self.flush {
            self.file.sync_all().map_err(io_err(&self.path))?;
        }
        Ok(self.file.metadata().map_err(io_err(&self.path))?.len())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadEntry {
    pub id: UploadId,
    pub has_bytes: bool,
    pub has_state: bool,
}

/// The uploads of every internal library of one data directory. Holds paths
/// only, so it is cheap to clone and can be used from any thread, beside the
/// writer. Its library list is a snapshot taken when it was made: libraries
/// are created only while no server runs.
#[derive(Clone)]
pub struct UploadArea {
    /// The staging folder of each internal library.
    staging: HashMap<LibraryId, PathBuf>,
    external: HashSet<LibraryId>,
    /// The folder of each internal library's originals, for `free_space`.
    originals: HashMap<LibraryId, PathBuf>,
    flush: bool,
}

impl UploadArea {
    /// `libraries`: each library with its originals folder, `None` for an external one.
    pub(crate) fn new(libraries: Vec<(LibraryId, Option<PathBuf>)>, staging_name: &str, flush: bool) -> Self {
        let mut staging = HashMap::new();
        let mut external = HashSet::new();
        let mut originals = HashMap::new();
        for (lib, root) in libraries {
            match root {
                Some(root) => {
                    staging.insert(lib.clone(), root.join(staging_name));
                    originals.insert(lib, root);
                }
                None => {
                    external.insert(lib);
                }
            }
        }
        Self {
            staging,
            external,
            originals,
            flush,
        }
    }

    fn dir(&self, lib: &LibraryId) -> Result<&Path> {
        if let Some(dir) = self.staging.get(lib) {
            Ok(dir)
        } else if self.external.contains(lib) {
            Err(StoreError::Unsupported("writing to an external library"))
        } else {
            Err(StoreError::UnknownLibrary(lib.to_string()))
        }
    }

    fn bytes_path(&self, lib: &LibraryId, id: &UploadId) -> Result<PathBuf> {
        Ok(self.dir(lib)?.join(format!("{UPLOAD_PREFIX}{id}{BYTES_EXT}")))
    }

    fn state_path(&self, lib: &LibraryId, id: &UploadId) -> Result<PathBuf> {
        Ok(self.dir(lib)?.join(format!("{UPLOAD_PREFIX}{id}{STATE_EXT}")))
    }

    /// Creates `u-<id>.upload` empty and writes the state. Creates the staging
    /// folder if it does not exist.
    pub fn create(&self, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Result<()> {
        let dir = self.dir(lib)?;
        create_dirs(dir, self.flush)?;
        let path = self.bytes_path(lib, id)?;
        let file = File::create_new(&path).map_err(io_err(&path))?;
        if self.flush {
            file.sync_all().map_err(io_err(&path))?;
            sync_dir(dir)?;
        }
        drop(file);
        self.put_state(lib, id, state)
    }

    pub fn state(&self, lib: &LibraryId, id: &UploadId) -> Result<Option<UploadState>> {
        match read_optional(&self.state_path(lib, id)?)? {
            Some(bytes) => UploadState::parse(&bytes).map(Some),
            None => Ok(None),
        }
    }

    /// Replaces the state file whole.
    pub fn put_state(&self, lib: &LibraryId, id: &UploadId, state: &UploadState) -> Result<()> {
        atomic_write(&self.state_path(lib, id)?, &state.to_bytes(), self.flush)
    }

    /// Opens the bytes for writing at `offset`: anything after `offset` is cut
    /// off first. A file shorter than `offset` is an error.
    pub fn open_append(&self, lib: &LibraryId, id: &UploadId, offset: u64) -> Result<Box<dyn UploadWrite>> {
        let path = self.bytes_path(lib, id)?;
        let mut file = OpenOptions::new().write(true).open(&path).map_err(io_err(&path))?;
        let len = file.metadata().map_err(io_err(&path))?.len();
        if len < offset {
            return Err(StoreError::Other(format!(
                "upload {id} has {len} bytes, which is fewer than the offset {offset}"
            )));
        }
        if len > offset {
            file.set_len(offset).map_err(io_err(&path))?;
        }
        file.seek(SeekFrom::Start(offset)).map_err(io_err(&path))?;
        Ok(Box::new(FileWriter {
            file,
            path,
            flush: self.flush,
        }))
    }

    /// Cuts the bytes back to `len` (a longer file loses its tail; a shorter
    /// one is left as it is). A missing file is not an error.
    pub fn cut_back(&self, lib: &LibraryId, id: &UploadId, len: u64) -> Result<()> {
        let path = self.bytes_path(lib, id)?;
        let file = match OpenOptions::new().write(true).open(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(io_err(&path)(e)),
        };
        if file.metadata().map_err(io_err(&path))?.len() > len {
            file.set_len(len).map_err(io_err(&path))?;
            if self.flush {
                file.sync_all().map_err(io_err(&path))?;
            }
        }
        Ok(())
    }

    /// Every upload of the library, sorted by id, with which of its two files exist.
    pub fn list(&self, lib: &LibraryId) -> Result<Vec<UploadEntry>> {
        let dir = self.dir(lib)?;
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(dir)(e)),
        };
        let mut found: BTreeMap<UploadId, (bool, bool)> = BTreeMap::new();
        for entry in entries {
            let entry = entry.map_err(io_err(dir))?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(rest) = name.strip_prefix(UPLOAD_PREFIX) else {
                continue;
            };
            let (stem, is_bytes) = match (rest.strip_suffix(BYTES_EXT), rest.strip_suffix(STATE_EXT)) {
                (Some(stem), _) => (stem, true),
                (None, Some(stem)) => (stem, false),
                _ => continue,
            };
            let Some(id) = UploadId::parse(stem) else { continue };
            let slot = found.entry(id).or_default();
            if is_bytes {
                slot.0 = true;
            } else {
                slot.1 = true;
            }
        }
        Ok(found
            .into_iter()
            .map(|(id, (has_bytes, has_state))| UploadEntry {
                id,
                has_bytes,
                has_state,
            })
            .collect())
    }

    /// Whether two uploads hold the same bytes. Their lengths differ for nearly
    /// every two files, so the bytes are read only when there is something to find.
    pub fn same_bytes(&self, lib: &LibraryId, one: &UploadId, other: &UploadId) -> Result<bool> {
        let (one, other) = (self.bytes_path(lib, one)?, self.bytes_path(lib, other)?);
        let mut a = File::open(&one).map_err(io_err(&one))?;
        let mut b = File::open(&other).map_err(io_err(&other))?;
        let len = a.metadata().map_err(io_err(&one))?.len();
        if len != b.metadata().map_err(io_err(&other))?.len() {
            return Ok(false);
        }
        let (mut from_a, mut from_b) = (vec![0; 1 << 20], vec![0; 1 << 20]);
        let mut left = len;
        while left > 0 {
            let n = left.min(from_a.len() as u64) as usize;
            a.read_exact(&mut from_a[..n]).map_err(io_err(&one))?;
            b.read_exact(&mut from_b[..n]).map_err(io_err(&other))?;
            if from_a[..n] != from_b[..n] {
                return Ok(false);
            }
            left -= n as u64;
        }
        Ok(true)
    }

    /// Removes both files; either being absent is not an error. Bytes first, then state.
    pub fn remove(&self, lib: &LibraryId, id: &UploadId) -> Result<()> {
        let bytes = remove_optional(&self.bytes_path(lib, id)?)?;
        let state = remove_optional(&self.state_path(lib, id)?)?;
        if self.flush && (bytes || state) {
            sync_dir(self.dir(lib)?)?;
        }
        Ok(())
    }

    /// Finds the library holding this upload's state file, across all internal libraries.
    pub fn find(&self, id: &UploadId) -> Result<Option<(LibraryId, UploadState)>> {
        let mut libs: Vec<&LibraryId> = self.staging.keys().collect();
        libs.sort();
        for lib in libs {
            if let Some(state) = self.state(lib, id)? {
                return Ok(Some((lib.clone(), state)));
            }
        }
        Ok(None)
    }

    /// Copies `src` into the library's staging folder, hashing as it goes, beside whoever writes
    /// the library: what `BlobStore::stage` does, for a thread that has no store. Dropping the
    /// answer removes the file, and the next open of the data directory removes one left behind.
    pub fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged> {
        stage_in(self.dir(lib)?, src)
    }

    /// Bytes free for an unprivileged writer on the filesystem of the library's
    /// originals; `None` where that is not known (not Unix).
    pub fn free_space(&self, lib: &LibraryId) -> Result<Option<u64>> {
        Ok(self.space(lib)?.map(|(free, _)| free))
    }

    /// `(free, total)` bytes of the filesystem of the library's originals, free
    /// as for an unprivileged writer; `None` where that is not known (not Unix).
    pub fn space(&self, lib: &LibraryId) -> Result<Option<(u64, u64)>> {
        self.dir(lib)?;
        #[cfg(unix)]
        {
            let root = &self.originals[lib];
            let st = rustix::fs::statvfs(root).map_err(|e| io_err(root)(e.into()))?;
            Ok(Some((
                st.f_bavail.saturating_mul(st.f_frsize),
                st.f_blocks.saturating_mul(st.f_frsize),
            )))
        }
        #[cfg(not(unix))]
        {
            // Read so that the field is used on every platform.
            let _ = &self.originals;
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BlobStore, Durability, NameHint, Stores};
    use fotela_protocol::{LibraryDoc, LocalDateTime, Slug, Timestamp};
    use std::io::Read;

    fn doc(n: u128, slug: &str, external: Option<&Path>) -> LibraryDoc {
        LibraryDoc {
            v: 1,
            library_id: LibraryId::from_u128(n),
            slug: Slug::parse(slug).unwrap(),
            name: slug.into(),
            created_at: Timestamp::from_unix_seconds(0),
            external_root: external.map(|p| p.to_str().unwrap().to_owned()),
        }
    }

    fn setup() -> (tempfile::TempDir, Stores, LibraryId) {
        let dir = tempfile::tempdir().unwrap();
        let mut stores = Stores::open_with(dir.path(), Durability::Skip).unwrap();
        let d = doc(1, "family", None);
        stores.create_library(&d).unwrap();
        (dir, stores, d.library_id)
    }

    fn id(n: u8) -> UploadId {
        UploadId::from_bytes(&[n; 16])
    }

    fn state() -> UploadState {
        UploadState {
            owner: Some("01J0".into()),
            name: "IMG_1.HEIC".into(),
            length: Some(10),
            stated_hash: Some(ContentHash::from_bytes(&[7; 32])),
            group: Some("g".into()),
            parts: 2,
            created_ms: 1_700_000_000_000,
            updated_ms: 1_700_000_000_500,
            offset: 4,
            complete: false,
            hash: None,
            guest: None,
        }
    }

    fn staging(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("originals/family/.staging")
    }

    fn write_all(area: &UploadArea, lib: &LibraryId, id: &UploadId, offset: u64, data: &[u8]) -> u64 {
        let mut w = area.open_append(lib, id, offset).unwrap();
        w.write_all(data).unwrap();
        w.sync().unwrap()
    }

    #[test]
    fn an_upload_id_is_32_lower_case_hex_characters() {
        let a = id(0xab);
        assert_eq!(a.as_str(), "ab".repeat(16));
        assert_eq!(UploadId::parse(a.as_str()), Some(a.clone()));
        assert_eq!(a.to_string(), a.as_str());
        assert_eq!(UploadId::parse(&"a".repeat(31)), None);
        assert_eq!(UploadId::parse(&"a".repeat(33)), None);
        assert_eq!(UploadId::parse(&"A".repeat(32)), None);
        assert_eq!(UploadId::parse("../../../../../../etc/passwd"), None);
        assert_eq!(UploadId::parse(&format!("{}/..", "a".repeat(29))), None);
    }

    #[test]
    fn an_upload_state_round_trips_and_a_wrong_one_does_not_parse() {
        let s = state();
        assert_eq!(UploadState::parse(&s.to_bytes()).unwrap(), s);
        let bare = UploadState {
            owner: None,
            length: None,
            stated_hash: None,
            group: None,
            parts: 1,
            complete: true,
            hash: Some(ContentHash::from_bytes(&[1; 32])),
            ..state()
        };
        assert_eq!(UploadState::parse(&bare.to_bytes()).unwrap(), bare);

        let text = String::from_utf8(s.to_bytes()).unwrap();
        let mut value: Value = serde_json::from_str(&text).unwrap();
        let refused = |v: &Value| UploadState::parse(v.to_string().as_bytes()).is_err();
        assert!(!refused(&value));
        for (key, wrong) in [
            ("v", json!(2)),
            ("offset", json!("4")),
            ("complete", json!(1)),
            ("hash", json!("nothash")),
            ("stated_hash", json!("ABC")),
            ("parts", json!(300)),
            ("name", Value::Null),
        ] {
            let mut v = value.clone();
            v[key] = wrong;
            assert!(refused(&v), "{key}");
        }
        for key in ["v", "owner", "name", "length", "group", "updated_ms", "hash"] {
            let mut v = value.clone();
            v.as_object_mut().unwrap().remove(key);
            assert!(refused(&v), "missing {key}");
        }
        value = json!([1]);
        assert!(refused(&value));
        assert!(UploadState::parse(b"not json").is_err());
    }

    #[test]
    fn a_guest_mark_is_written_only_when_present_and_read_back() {
        let plain = String::from_utf8(state().to_bytes()).unwrap();
        assert!(!plain.contains("guest"));
        let marked = UploadState {
            guest: Some(GuestMark {
                link_id: "01J0LINK".into(),
                guest_id: "ab".repeat(16),
                name: "Aunt May".into(),
            }),
            ..state()
        };
        let text = String::from_utf8(marked.to_bytes()).unwrap();
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["guest"]["link_id"], "01J0LINK");
        assert_eq!(value["guest"]["name"], "Aunt May");
        assert_eq!(UploadState::parse(text.as_bytes()).unwrap(), marked);
        let mut broken = value.clone();
        broken["guest"] = json!({"link_id": "x"});
        assert!(UploadState::parse(broken.to_string().as_bytes()).is_err());
    }

    #[test]
    fn bytes_appended_at_an_offset_replace_what_was_after_it() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        let u = id(1);
        area.create(&lib, &u, &state()).unwrap();
        assert_eq!(write_all(&area, &lib, &u, 0, b"hello world"), 11);
        assert_eq!(write_all(&area, &lib, &u, 5, b"_there"), 11);
        let path = staging(&dir).join(format!("u-{u}.upload"));
        assert_eq!(fs::read(&path).unwrap(), b"hello_there");
        assert_eq!(write_all(&area, &lib, &u, 5, b"!"), 6);
        assert_eq!(fs::read(&path).unwrap(), b"hello!");
    }

    #[test]
    fn opening_at_an_offset_past_the_end_is_refused() {
        let (_dir, stores, lib) = setup();
        let area = stores.upload_area();
        let u = id(1);
        area.create(&lib, &u, &state()).unwrap();
        write_all(&area, &lib, &u, 0, b"abc");
        assert!(area.open_append(&lib, &u, 4).is_err());
        assert!(area.open_append(&lib, &u, 3).is_ok());
    }

    #[test]
    fn cut_back_shortens_and_never_lengthens() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        let u = id(1);
        area.create(&lib, &u, &state()).unwrap();
        write_all(&area, &lib, &u, 0, b"abcdef");
        let path = staging(&dir).join(format!("u-{u}.upload"));
        area.cut_back(&lib, &u, 100).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"abcdef");
        area.cut_back(&lib, &u, 2).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ab");
        area.remove(&lib, &u).unwrap();
        area.cut_back(&lib, &u, 1).unwrap();
    }

    #[test]
    fn list_reports_which_of_the_two_files_exist() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        assert_eq!(area.list(&lib).unwrap(), vec![]);
        area.create(&lib, &id(2), &state()).unwrap();
        area.create(&lib, &id(1), &state()).unwrap();
        area.create(&lib, &id(3), &state()).unwrap();
        fs::remove_file(staging(&dir).join(format!("u-{}.json", id(1)))).unwrap();
        fs::remove_file(staging(&dir).join(format!("u-{}.upload", id(3)))).unwrap();
        fs::write(staging(&dir).join("s-123"), b"x").unwrap();
        fs::write(staging(&dir).join("u-nothex.upload"), b"x").unwrap();
        let entry = |n, has_bytes, has_state| UploadEntry {
            id: id(n),
            has_bytes,
            has_state,
        };
        assert_eq!(
            area.list(&lib).unwrap(),
            vec![entry(1, true, false), entry(2, true, true), entry(3, false, true)]
        );
        area.remove(&lib, &id(1)).unwrap();
        area.remove(&lib, &id(1)).unwrap();
        assert_eq!(area.list(&lib).unwrap().len(), 2);
    }

    #[test]
    fn an_upload_survives_clear_staging_and_an_import_scratch_file_does_not() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        let u = id(1);
        area.create(&lib, &u, &state()).unwrap();
        write_all(&area, &lib, &u, 0, b"partial");
        let scratch = stores.stage(&lib, &mut &b"import"[..]).unwrap();
        let scratch_path = scratch.path.clone();
        assert!(scratch_path.exists());
        std::mem::forget(scratch);
        fs::write(staging(&dir).join("stray"), b"x").unwrap();
        stores.clear_staging(&lib).unwrap();
        assert!(!scratch_path.exists());
        assert!(!staging(&dir).join("stray").exists());
        assert_eq!(fs::read(staging(&dir).join(format!("u-{u}.upload"))).unwrap(), b"partial");
        assert_eq!(area.state(&lib, &u).unwrap(), Some(state()));
    }

    #[test]
    fn the_blob_listing_never_yields_an_upload() {
        let (_dir, stores, lib) = setup();
        let area = stores.upload_area();
        area.create(&lib, &id(1), &state()).unwrap();
        write_all(&area, &lib, &id(1), 0, b"x");
        assert_eq!(stores.list(&lib).unwrap().count(), 0);
    }

    fn hint(captured: Option<&str>, ext: &'static str, stem_of: Option<crate::Locator>) -> NameHint {
        NameHint {
            captured: captured.map(|s| LocalDateTime::parse(s).unwrap()),
            ext,
            stem_of,
            purged: 0,
        }
    }

    #[test]
    fn a_staged_upload_has_the_hash_of_its_bytes_and_commit_moves_it() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        let u = id(1);
        area.create(&lib, &u, &state()).unwrap();
        write_all(&area, &lib, &u, 0, b"the picture");
        let staged = stores.stage_upload(&lib, &u).unwrap();
        assert_eq!(staged.len(), 11);
        assert_eq!(staged.content_hash().as_str(), blake3::hash(b"the picture").to_hex().as_str());
        stores.sync_staged(&[&staged]).unwrap();
        let committed = stores
            .commit(&lib, staged, &hint(Some("2020-05-06T07:08:09"), "jpg", None))
            .unwrap();
        let mut bytes = Vec::new();
        stores
            .open(&lib, &committed.locator)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, b"the picture");
        assert!(!staging(&dir).join(format!("u-{u}.upload")).exists());
        assert!(staging(&dir).join(format!("u-{u}.json")).exists());
    }

    #[test]
    fn find_original_finds_a_committed_file_by_its_hash_and_a_video_by_its_primary() {
        let (_dir, stores, lib) = setup();
        let commit = |data: &[u8], h: NameHint| {
            let staged = stores.stage(&lib, &mut &data[..]).unwrap();
            stores.commit(&lib, staged, &h).unwrap().locator
        };
        let picture = commit(b"picture bytes", hint(Some("2021-01-02T03:04:05"), "heic", None));
        let other = commit(b"another picture", hint(Some("2021-01-02T03:04:06"), "heic", None));
        let video = commit(b"video bytes", hint(None, "mov", Some(picture.clone())));
        let h = |d: &[u8]| ContentHash::from_bytes(blake3::hash(d).as_bytes());
        assert_eq!(
            stores.find_original(&lib, &h(b"picture bytes"), 0, None).unwrap(),
            Some(picture.clone())
        );
        assert_eq!(
            stores.find_original(&lib, &h(b"another picture"), 0, None).unwrap(),
            Some(other)
        );
        // A video is named after its primary, without a hash.
        assert_eq!(stores.find_original(&lib, &h(b"video bytes"), 0, None).unwrap(), None);
        assert_eq!(
            stores.find_original(&lib, &h(b"video bytes"), 0, Some(&picture)).unwrap(),
            Some(video)
        );
        assert_eq!(
            stores.find_original(&lib, &h(b"never imported"), 0, Some(&picture)).unwrap(),
            None
        );
    }

    #[test]
    fn an_external_library_refuses_uploads() {
        let (dir, mut stores, _lib) = setup();
        let folder = tempfile::tempdir().unwrap();
        let ext = doc(2, "trips", Some(folder.path()));
        stores.create_library(&ext).unwrap();
        let area = stores.upload_area();
        let (lib, u) = (&ext.library_id, id(1));
        let unsupported = |e: StoreError| matches!(e, StoreError::Unsupported(_));
        assert!(unsupported(area.create(lib, &u, &state()).unwrap_err()));
        assert!(unsupported(area.state(lib, &u).unwrap_err()));
        assert!(unsupported(area.list(lib).unwrap_err()));
        assert!(unsupported(area.free_space(lib).unwrap_err()));
        assert!(unsupported(area.space(lib).unwrap_err()));
        assert!(unsupported(stores.stage_upload(lib, &u).unwrap_err()));
        let unknown = LibraryId::from_u128(99);
        assert!(matches!(area.list(&unknown).unwrap_err(), StoreError::UnknownLibrary(_)));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
        assert!(!dir.path().join("originals/trips").exists());
    }

    #[test]
    fn find_returns_the_library_of_an_upload() {
        let (_dir, mut stores, family) = setup();
        let trips = doc(3, "trips", None);
        stores.create_library(&trips).unwrap();
        let area = stores.upload_area();
        area.create(&trips.library_id, &id(5), &state()).unwrap();
        let (lib, found) = area.find(&id(5)).unwrap().unwrap();
        assert_eq!(lib, trips.library_id);
        assert_eq!(found, state());
        assert!(area.find(&id(6)).unwrap().is_none());
        assert_ne!(lib, family);
        #[cfg(unix)]
        {
            assert!(area.free_space(&family).unwrap().unwrap() > 0);
            let (free, total) = area.space(&family).unwrap().unwrap();
            assert!(total >= free && total > 0);
        }
    }

    #[test]
    fn a_file_staged_beside_the_store_is_hashed_and_gone_when_dropped() {
        let (dir, stores, lib) = setup();
        let area = stores.upload_area();
        let staged = area.stage(&lib, &mut &b"hello"[..]).unwrap();
        assert_eq!(staged.len(), 5);
        assert_eq!(staged.content_hash().as_str(), blake3::hash(b"hello").to_hex().as_str());
        let names = || -> Vec<String> {
            let all = fs::read_dir(staging(&dir)).unwrap();
            all.map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
        };
        assert!(names()[0].starts_with("s-"), "cleared at the next open, unlike an upload");
        assert!(area.list(&lib).unwrap().is_empty(), "not an upload");
        drop(staged);
        assert!(names().is_empty());

        // Half a file, then an error.
        struct Breaks(bool);
        impl Read for Breaks {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::replace(&mut self.0, true) {
                    return Err(std::io::Error::other("gone"));
                }
                buf[..3].copy_from_slice(b"abc");
                Ok(3)
            }
        }
        assert!(area.stage(&lib, &mut Breaks(false)).is_err());
        assert!(names().is_empty());
    }
}
