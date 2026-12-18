//! Search vectors: one packed table per (library, model identity), the only
//! code that knows its layout and its place (`derived/<slug>/vectors-<identity>/`).
//!
//! A cache like the thumbnails: deleting it costs only the time to embed the
//! photos again, so nothing is flushed and no record has a checksum. Two
//! files, appended in step, so that opening reads only the small one:
//!
//! ```text
//! rows      header 64 B, then one 36-byte record per slot:
//!           content hash (32 bytes) | live u8 | orientation u8 | pixels u8 | 0
//! vectors   header 64 B, then one record per slot: dim f32, little-endian
//! header    magic (8) | generation u64 | dim u16 | encoding u8 (0: f32) |
//!           identity length u8 | identity (40, zero padded) | 0 (4)
//! ```
//!
//! An append writes the vector first and the row second, so the row is the
//! commit point; a slot is never reused. At open, rows and vectors past the
//! shorter of the two are cut off, and the files are rewritten without dead
//! rows when more than a quarter are dead; both headers then carry the next
//! generation, so a rewrite cut short leaves headers that disagree, and a
//! table whose headers disagree with each other or with its space is started
//! afresh rather than mixed. A vector that is not of unit length (the zeros a
//! power cut can leave) is never scanned, and is killed when found.
//!
//! One [`VectorTable`] per table per process, behind a read-write lock: the
//! worker appends, a purge kills, a search scans. The files are opened for
//! each operation and not kept open, so a table can be removed at any time.

use crate::fsutil::{create_dirs, io_err, unique_name};
use crate::{Result, StoreError};
use fotela_protocol::{ContentHash, LibraryId};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// The longest vector a table takes.
pub const MAX_DIM: u16 = 4096;
/// The prefix of a table's folder under `derived/<slug>/`.
pub(crate) const FOLDER_PREFIX: &str = "vectors-";
const IDENTITY_MAX: usize = 40;
const HEADER: u64 = 64;
const ROW: u64 = 36;
const ROWS_MAGIC: &[u8; 8] = b"frows\0v1";
const VECTORS_MAGIC: &[u8; 8] = b"fvecs\0v1";
/// How far from 1 a stored vector's length may be.
const UNIT_TOLERANCE: f64 = 1e-3;
/// A scan reads at most this many bytes at once.
const CHUNK: u64 = 4 << 20;

/// What the vectors of a table are: the model identity that made them and
/// their length. Vectors of two spaces are never compared.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VectorSpace {
    identity: String,
    dim: u16,
}

impl VectorSpace {
    /// `identity` is 1 to 40 of `a-z`, `0-9` and `-`; `dim` 1 to [`MAX_DIM`].
    pub fn new(identity: &str, dim: u16) -> Result<VectorSpace> {
        if !valid_identity(identity) || !(1..=MAX_DIM).contains(&dim) {
            return Err(StoreError::BadKey(format!("vector space {identity}/{dim}")));
        }
        Ok(VectorSpace {
            identity: identity.to_owned(),
            dim,
        })
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    pub fn dim(&self) -> u16 {
        self.dim
    }
}

fn valid_identity(identity: &str) -> bool {
    (1..=IDENTITY_MAX).contains(&identity.len())
        && identity
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Where a photo's vector is, and what it was made from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub index: u32,
    /// The orientation the photo was turned upright with.
    pub orientation: u8,
    /// The version of the decoding of its pixels, so that a deliberate
    /// re-index can find the vectors made by an older one.
    pub pixels: u8,
}

/// The vectors of one library in one space.
pub struct VectorTable {
    dir: PathBuf,
    space: VectorSpace,
    inner: RwLock<Table>,
}

impl std::fmt::Debug for VectorTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VectorTable").field("space", &self.space).finish()
    }
}

struct Table {
    /// The live slot of each photo.
    slots: HashMap<ContentHash, Slot>,
    /// Whether each slot is live, by index.
    live: Vec<bool>,
    /// Set once the table's files are removed: it takes nothing any more.
    removed: bool,
}

/// Every operation that reads or writes a table, so that its files are named
/// in one place.
struct Files {
    rows: PathBuf,
    vectors: PathBuf,
}

impl Files {
    fn of(dir: &Path) -> Files {
        Files {
            rows: dir.join("rows"),
            vectors: dir.join("vectors"),
        }
    }
}

fn header(magic: &[u8; 8], generation: u64, space: &VectorSpace) -> [u8; HEADER as usize] {
    let mut h = [0u8; HEADER as usize];
    h[..8].copy_from_slice(magic);
    h[8..16].copy_from_slice(&generation.to_le_bytes());
    h[16..18].copy_from_slice(&space.dim.to_le_bytes());
    h[18] = 0;
    h[19] = space.identity.len() as u8;
    h[20..20 + space.identity.len()].copy_from_slice(space.identity.as_bytes());
    h
}

/// The generation and space a header names, if it is one.
fn read_header(bytes: &[u8], magic: &[u8; 8]) -> Option<(u64, VectorSpace)> {
    if bytes.len() < HEADER as usize || &bytes[..8] != magic || bytes[18] != 0 {
        return None;
    }
    let generation = u64::from_le_bytes(bytes[8..16].try_into().ok()?);
    let dim = u16::from_le_bytes(bytes[16..18].try_into().ok()?);
    let len = usize::from(bytes[19]);
    let identity = std::str::from_utf8(bytes.get(20..20 + len)?).ok()?;
    if len > IDENTITY_MAX || bytes[20 + len..HEADER as usize].iter().any(|b| *b != 0) {
        return None;
    }
    Some((generation, VectorSpace::new(identity, dim).ok()?))
}

fn hash_bytes(hash: &ContentHash) -> [u8; 32] {
    let hex = hash.as_str().as_bytes();
    let nibble = |c: u8| if c.is_ascii_digit() { c - b'0' } else { c - b'a' + 10 };
    std::array::from_fn(|i| (nibble(hex[2 * i]) << 4) | nibble(hex[2 * i + 1]))
}

fn file_len(path: &Path) -> Result<Option<u64>> {
    match fs::metadata(path) {
        Ok(meta) => Ok(Some(meta.len())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(path)(e)),
    }
}

fn read_start(path: &Path, n: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(n);
    match File::open(path) {
        Ok(f) => f.take(n as u64).read_to_end(&mut bytes).map_err(io_err(path))?,
        Err(e) if e.kind() == ErrorKind::NotFound => 0,
        Err(e) => return Err(io_err(path)(e)),
    };
    Ok(bytes)
}

fn write_at(path: &Path, at: u64, bytes: &[u8]) -> Result<()> {
    let mut f = File::options().write(true).open(path).map_err(io_err(path))?;
    f.seek(SeekFrom::Start(at)).map_err(io_err(path))?;
    f.write_all(bytes).map_err(io_err(path))
}

impl VectorTable {
    /// Opens the table in `dir`, of `space`, or else of the space its headers
    /// name (`None` when they name none: there is no table there). Cuts off a
    /// torn tail, starts afresh when the headers disagree with `space` or with
    /// each other, and rewrites the files without their dead rows when more
    /// than a quarter of them are dead.
    pub(crate) fn open(dir: &Path, space: Option<&VectorSpace>) -> Result<Option<VectorTable>> {
        let files = Files::of(dir);
        let rows_head = read_header(&read_start(&files.rows, HEADER as usize)?, ROWS_MAGIC);
        let vectors_head = read_header(&read_start(&files.vectors, HEADER as usize)?, VECTORS_MAGIC);
        let agreed = match (&rows_head, &vectors_head) {
            (Some(r), Some(v)) if r == v && space.is_none_or(|s| *s == r.1) => Some(r.clone()),
            _ => None,
        };
        let Some((generation, space)) = agreed.or_else(|| space.map(|s| (0, s.clone()))) else {
            return Ok(None);
        };
        if rows_head.as_ref().is_none_or(|r| r.0 != generation || r.1 != space)
            || vectors_head.as_ref().is_none_or(|v| v.0 != generation || v.1 != space)
        {
            Self::write_fresh(dir, &files, &space, generation, &[])?;
        }
        let rows = fs::read(&files.rows).map_err(io_err(&files.rows))?;
        let vector_bytes = u64::from(space.dim) * 4;
        let vectors_len = file_len(&files.vectors)?.unwrap_or(0);
        let count = ((rows.len() as u64 - HEADER) / ROW).min(vectors_len.saturating_sub(HEADER) / vector_bytes);
        let mut table = Table {
            slots: HashMap::new(),
            live: Vec::with_capacity(count as usize),
            removed: false,
        };
        let mut records = Vec::with_capacity(count as usize);
        for index in 0..count as u32 {
            let at = (HEADER + u64::from(index) * ROW) as usize;
            let row: &[u8; ROW as usize] = rows[at..at + ROW as usize].try_into().expect("a whole row");
            let hash = ContentHash::from_bytes(row[..32].try_into().expect("32 bytes"));
            let slot = Slot {
                index,
                orientation: row[33],
                pixels: row[34],
            };
            let live = row[32] == 1;
            if live && let Some(earlier) = table.slots.insert(hash.clone(), slot) {
                // Only the latest of two live rows of one photo counts.
                table.live[earlier.index as usize] = false;
            }
            table.live.push(live);
            records.push((hash, slot));
        }
        let table_len = |n: u64| (HEADER + n * ROW, HEADER + n * vector_bytes);
        let (rows_len, vectors_len_wanted) = table_len(count);
        if rows.len() as u64 > rows_len || vectors_len > vectors_len_wanted {
            for (path, len) in [(&files.rows, rows_len), (&files.vectors, vectors_len_wanted)] {
                File::options()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.set_len(len))
                    .map_err(io_err(path))?;
            }
        }
        let dead = table.live.iter().filter(|l| !**l).count();
        let table = if dead > 0 && dead * 4 > table.live.len() {
            let mut kept: Vec<(ContentHash, Slot)> = records.into_iter().filter(|(_, s)| table.live[s.index as usize]).collect();
            kept.sort_by_key(|(_, s)| s.index);
            Self::compact(dir, &files, &space, generation, &kept)?
        } else {
            table
        };
        Ok(Some(VectorTable {
            dir: dir.to_path_buf(),
            space,
            inner: RwLock::new(table),
        }))
    }

    /// Writes both files anew with `generation + 1` and the vectors of
    /// `kept`, in that order, and returns the table they hold.
    fn compact(dir: &Path, files: &Files, space: &VectorSpace, generation: u64, kept: &[(ContentHash, Slot)]) -> Result<Table> {
        let vector_bytes = usize::from(space.dim) * 4;
        let mut vectors = Vec::with_capacity(kept.len() * vector_bytes);
        let mut file = File::open(&files.vectors).map_err(io_err(&files.vectors))?;
        let mut one = vec![0u8; vector_bytes];
        for (_, slot) in kept {
            file.seek(SeekFrom::Start(HEADER + u64::from(slot.index) * vector_bytes as u64))
                .and_then(|_| file.read_exact(&mut one))
                .map_err(io_err(&files.vectors))?;
            vectors.extend_from_slice(&one);
        }
        drop(file);
        let renumbered: Vec<(ContentHash, Slot)> = kept
            .iter()
            .enumerate()
            .map(|(i, (h, s))| (h.clone(), Slot { index: i as u32, ..*s }))
            .collect();
        Self::write_fresh_with(dir, files, space, generation + 1, &renumbered, &vectors)?;
        Ok(Table {
            slots: renumbered.iter().map(|(h, s)| (h.clone(), *s)).collect(),
            live: vec![true; renumbered.len()],
            removed: false,
        })
    }

    fn write_fresh(dir: &Path, files: &Files, space: &VectorSpace, generation: u64, rows: &[(ContentHash, Slot)]) -> Result<()> {
        Self::write_fresh_with(dir, files, space, generation, rows, &[])
    }

    /// Replaces both files, the vectors first: a crash between the two
    /// renames leaves headers of two generations, which the next open does
    /// not mix.
    fn write_fresh_with(
        dir: &Path,
        files: &Files,
        space: &VectorSpace,
        generation: u64,
        rows: &[(ContentHash, Slot)],
        vectors: &[u8],
    ) -> Result<()> {
        create_dirs(dir, false)?;
        let mut row_bytes = header(ROWS_MAGIC, generation, space).to_vec();
        for (hash, slot) in rows {
            row_bytes.extend_from_slice(&hash_bytes(hash));
            row_bytes.extend_from_slice(&[1, slot.orientation, slot.pixels, 0]);
        }
        let mut vector_bytes = header(VECTORS_MAGIC, generation, space).to_vec();
        vector_bytes.extend_from_slice(vectors);
        for (path, bytes) in [(&files.vectors, &vector_bytes), (&files.rows, &row_bytes)] {
            let tmp = dir.join(unique_name(".tmp-"));
            let written = fs::write(&tmp, bytes)
                .and_then(|()| fs::rename(&tmp, path))
                .map_err(io_err(path));
            if written.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            written?;
        }
        Ok(())
    }

    pub fn space(&self) -> &VectorSpace {
        &self.space
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Table> {
        // A panic while the lock was held leaves at worst a slot unwritten,
        // which the next open cuts off.
        self.inner.read().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Table> {
        self.inner.write().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The live slot of the photo with `hash`.
    pub fn get(&self, hash: &ContentHash) -> Option<Slot> {
        self.read().slots.get(hash).copied()
    }

    /// How many photos have a live vector.
    pub fn len(&self) -> usize {
        self.read().slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The photos that have a live vector, in no particular order.
    pub fn hashes(&self) -> Vec<ContentHash> {
        self.read().slots.keys().cloned().collect()
    }

    /// Stores `vector` (of this space's length, finite, of unit length) for
    /// the photo with `hash`, in place of any it had.
    pub fn append(&self, hash: &ContentHash, orientation: u8, pixels: u8, vector: &[f32]) -> Result<Slot> {
        if vector.len() != usize::from(self.space.dim) || !is_unit(vector) {
            return Err(StoreError::Other(format!(
                "a vector of {} numbers that is not a unit vector of {}",
                vector.len(),
                self.space.dim
            )));
        }
        let files = Files::of(&self.dir);
        let mut table = self.write();
        if table.removed {
            return Err(StoreError::Other(format!(
                "the vectors of {} were removed",
                self.space.identity
            )));
        }
        if let Some(old) = table.slots.get(hash).copied() {
            Self::mark(&files, &mut table, old.index)?;
            table.slots.remove(hash);
        }
        let index = table.live.len() as u32;
        let vector_bytes = u64::from(self.space.dim) * 4;
        let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        write_at(&files.vectors, HEADER + u64::from(index) * vector_bytes, &bytes)?;
        let mut row = hash_bytes(hash).to_vec();
        row.extend_from_slice(&[1, orientation, pixels, 0]);
        write_at(&files.rows, HEADER + u64::from(index) * ROW, &row)?;
        let slot = Slot {
            index,
            orientation,
            pixels,
        };
        table.live.push(true);
        table.slots.insert(hash.clone(), slot);
        Ok(slot)
    }

    /// Kills the vector of the photo with `hash`, and says whether it had one.
    pub fn kill(&self, hash: &ContentHash) -> Result<bool> {
        let files = Files::of(&self.dir);
        let mut table = self.write();
        if table.removed {
            return Ok(false);
        }
        let Some(slot) = table.slots.remove(hash) else {
            return Ok(false);
        };
        Self::mark(&files, &mut table, slot.index)?;
        Ok(true)
    }

    /// Clears the live byte of slot `index`, in place.
    fn mark(files: &Files, table: &mut Table, index: u32) -> Result<()> {
        write_at(&files.rows, HEADER + u64::from(index) * ROW + 32, &[0])?;
        table.live[index as usize] = false;
        Ok(())
    }

    /// Calls `f` with each live slot of `slots` and its vector, in the order
    /// of the slots. A vector that is not of unit length is not given to `f`
    /// and is killed. Slots out of range are passed over.
    pub fn scan(&self, slots: &[u32], mut f: impl FnMut(u32, &[f32])) -> Result<()> {
        let mut wanted = slots.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        let files = Files::of(&self.dir);
        let dim = usize::from(self.space.dim);
        let vector_bytes = dim as u64 * 4;
        let mut bad = Vec::new();
        {
            let table = self.read();
            if table.removed {
                return Ok(());
            }
            wanted.retain(|s| table.live.get(*s as usize).copied().unwrap_or(false));
            if wanted.is_empty() {
                return Ok(());
            }
            let mut file = File::open(&files.vectors).map_err(io_err(&files.vectors))?;
            let mut buffer = Vec::new();
            let mut vector = vec![0f32; dim];
            let mut i = 0;
            while i < wanted.len() {
                // One read for the run of wanted slots that fits in a chunk.
                let first = wanted[i];
                let mut last = first;
                let mut j = i + 1;
                while j < wanted.len() && u64::from(wanted[j] - first + 1) * vector_bytes <= CHUNK {
                    last = wanted[j];
                    j += 1;
                }
                let len = (u64::from(last - first) + 1) * vector_bytes;
                buffer.resize(len as usize, 0);
                file.seek(SeekFrom::Start(HEADER + u64::from(first) * vector_bytes))
                    .and_then(|_| file.read_exact(&mut buffer))
                    .map_err(io_err(&files.vectors))?;
                for &slot in &wanted[i..j] {
                    let at = (u64::from(slot - first) * vector_bytes) as usize;
                    for (k, v) in vector.iter_mut().enumerate() {
                        let b = at + 4 * k;
                        *v = f32::from_le_bytes([buffer[b], buffer[b + 1], buffer[b + 2], buffer[b + 3]]);
                    }
                    if is_unit(&vector) {
                        f(slot, &vector);
                    } else {
                        bad.push(slot);
                    }
                }
                i = j;
            }
        }
        if !bad.is_empty() {
            let mut table = self.write();
            for slot in bad {
                if table.live.get(slot as usize).copied().unwrap_or(false) {
                    Self::mark(&files, &mut table, slot)?;
                    table.slots.retain(|_, s| s.index != slot);
                }
            }
        }
        Ok(())
    }

    /// Removes the table's files; it takes nothing from then on.
    fn remove(&self) -> Result<()> {
        let mut table = self.write();
        table.removed = true;
        table.slots.clear();
        match fs::remove_dir_all(&self.dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err(&self.dir)(e)),
        }
    }
}

fn is_unit(vector: &[f32]) -> bool {
    let length = vector.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
    vector.iter().all(|v| v.is_finite()) && (length - 1.0).abs() <= UNIT_TOLERANCE
}

/// Search vectors, by library and space. Paths never leave the store.
pub trait VectorStore: Send + Sync {
    /// The table of `space` for `lib`, opened once per process and kept.
    fn vectors(&self, lib: &LibraryId, space: &VectorSpace) -> Result<Arc<VectorTable>>;
    /// The identities of the spaces `lib` has tables of.
    fn vector_spaces(&self, lib: &LibraryId) -> Result<Vec<String>>;
    /// Removes the table of `identity` for `lib`, and says whether there was one.
    fn remove_vector_space(&self, lib: &LibraryId, identity: &str) -> Result<bool>;
}

/// The tables a store has opened, so that each is opened once per process:
/// a clone shares them ([`crate::Stores::share_vectors_with`]).
#[derive(Default, Clone)]
pub(crate) struct Tables(Arc<std::sync::Mutex<TableMap>>);

/// The open tables, by library and identity.
type TableMap = HashMap<(LibraryId, String), Arc<VectorTable>>;

impl Tables {
    fn lock(&self) -> std::sync::MutexGuard<'_, TableMap> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The table in `root/vectors-<identity>`, opened if it was not.
    pub(crate) fn get(&self, root: &Path, lib: &LibraryId, space: &VectorSpace) -> Result<Arc<VectorTable>> {
        let mut tables = self.lock();
        let key = (lib.clone(), space.identity.clone());
        if let Some(table) = tables.get(&key) {
            if table.space != *space {
                return Err(StoreError::Other(format!(
                    "the vectors of {} are of {} numbers, not {}",
                    space.identity, table.space.dim, space.dim
                )));
            }
            return Ok(Arc::clone(table));
        }
        let dir = root.join(format!("{FOLDER_PREFIX}{}", space.identity));
        let table = Arc::new(VectorTable::open(&dir, Some(space))?.expect("opened with a space"));
        tables.insert(key, Arc::clone(&table));
        Ok(table)
    }

    /// The identities of the tables in `root`.
    pub(crate) fn identities(root: &Path) -> Result<Vec<String>> {
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(io_err(root)(e)),
        };
        let mut out = Vec::new();
        for entry in entries {
            let entry = entry.map_err(io_err(root))?;
            if !entry.file_type().map_err(io_err(root))?.is_dir() {
                continue;
            }
            if let Some(identity) = entry
                .file_name()
                .to_str()
                .and_then(|n| n.strip_prefix(FOLDER_PREFIX))
                .filter(|i| valid_identity(i))
            {
                out.push(identity.to_owned());
            }
        }
        out.sort();
        Ok(out)
    }

    /// Kills the vector of `hash` in every table of `lib` in `root`, opening
    /// those not opened yet, and says how many it killed.
    pub(crate) fn kill_everywhere(&self, root: &Path, lib: &LibraryId, hash: &ContentHash) -> Result<u32> {
        let mut killed = 0;
        for identity in Self::identities(root)? {
            let key = (lib.clone(), identity.clone());
            let open = self.lock().get(&key).cloned();
            let table = match open {
                Some(table) => table,
                None => {
                    let dir = root.join(format!("{FOLDER_PREFIX}{identity}"));
                    let Some(table) = VectorTable::open(&dir, None)? else {
                        continue;
                    };
                    if table.space.identity != identity {
                        continue;
                    }
                    let mut tables = self.lock();
                    Arc::clone(tables.entry(key).or_insert_with(|| Arc::new(table)))
                }
            };
            killed += u32::from(table.kill(hash)?);
        }
        Ok(killed)
    }

    /// Removes the table of `identity` in `root`, opened or not.
    pub(crate) fn remove(&self, root: &Path, lib: &LibraryId, identity: &str) -> Result<bool> {
        if !valid_identity(identity) {
            return Err(StoreError::BadKey(identity.to_owned()));
        }
        let dir = root.join(format!("{FOLDER_PREFIX}{identity}"));
        let opened = self.lock().remove(&(lib.clone(), identity.to_owned()));
        let existed = dir.is_dir();
        match opened {
            Some(table) => table.remove()?,
            None if existed => fs::remove_dir_all(&dir).map_err(io_err(&dir))?,
            None => {}
        }
        Ok(existed)
    }
}
