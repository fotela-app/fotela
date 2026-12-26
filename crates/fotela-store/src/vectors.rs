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
//! In an encrypted library each file is a file of records: the header is record
//! 0 and slot *i* is record *i* + 1 (`docs/reference/encrypted-format.md`,
//! A.4). A row that does not open is dead, a vector that does not is killed.
//!
//! One [`VectorTable`] per table per process, behind a read-write lock: the
//! worker appends, a purge kills, a search scans. The files are opened for
//! each operation and not kept open, so a table can be removed at any time.

use crate::fsutil::{atomic_write, io_err, name_of};
use crate::{Result, StoreError};
use fotela_protocol::{ContentHash, LibraryId};
use fotela_seal::{HEADER_LEN, Kind, RECORD_OVERHEAD, Records, Scope, SealError};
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
/// How far from 1 a stored vector's length may be.
const UNIT_TOLERANCE: f64 = 1e-3;
/// A scan reads at most this many bytes at once.
const CHUNK: usize = 4 << 20;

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
    rows: Side,
    vectors: Side,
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

/// One of a table's two files: slots of one length after a header.
struct Side {
    path: PathBuf,
    /// The bytes of one slot, in the clear.
    slot: usize,
    /// What seals its slots, in an encrypted library.
    seal: Option<Records>,
}

const ROWS: (&str, &[u8; 8]) = ("rows", b"frows\0v1");
const VECTORS: (&str, &[u8; 8]) = ("vectors", b"fvecs\0v1");

/// The name a table's file is sealed under: `vectors-<identity>/<file>`.
fn sealed_name(dir: &Path, file: &str) -> String {
    format!("{}/{file}", name_of(dir))
}

impl Side {
    /// The file of this name in `dir`, with the generation and the space its header names. `None`
    /// when there is none, or its header is not one.
    fn read(dir: &Path, (name, magic): (&str, &[u8; 8]), scope: Option<&Scope>) -> Result<Option<(Self, u64, VectorSpace)>> {
        let path = dir.join(name);
        let mut start = read_start(&path, HEADER_LEN + RECORD_OVERHEAD + HEADER as usize)?;
        let (seal, head) = match scope {
            None => (None, read_header(&start, magic)),
            Some(scope) => {
                let Some((header, first)) = start.split_first_chunk_mut::<HEADER_LEN>() else {
                    return Ok(None);
                };
                let Ok(records) = Records::open(scope, Kind::Vectors, &sealed_name(dir, name), header) else {
                    return Ok(None);
                };
                let head = records.open_in_place(0, first).and_then(|h| read_header(h, magic));
                (Some(records), head)
            }
        };
        Ok(head.map(|(generation, space)| {
            let slot = if name == ROWS.0 {
                ROW as usize
            } else {
                usize::from(space.dim) * 4
            };
            (Self { path, slot, seal }, generation, space)
        }))
    }

    /// The bytes one slot takes in the file.
    fn stride(&self) -> usize {
        self.slot + if self.seal.is_some() { RECORD_OVERHEAD } else { 0 }
    }

    /// Where slot `index` begins.
    fn at(&self, index: u64) -> u64 {
        let sealed = if self.seal.is_some() {
            HEADER_LEN + RECORD_OVERHEAD
        } else {
            0
        };
        sealed as u64 + HEADER + index * self.stride() as u64
    }

    fn len(&self) -> Result<u64> {
        Ok(fs::metadata(&self.path).map_err(io_err(&self.path))?.len())
    }

    /// How many whole slots the file has.
    fn count(&self) -> Result<u64> {
        Ok(self.len()?.saturating_sub(self.at(0)) / self.stride() as u64)
    }

    /// Cuts off what is after the first `count` slots.
    fn cut(&self, count: u64) -> Result<()> {
        if self.len()? > self.at(count) {
            let file = File::options().write(true).open(&self.path);
            file.and_then(|f| f.set_len(self.at(count))).map_err(io_err(&self.path))?;
        }
        Ok(())
    }

    /// Reads the slots from `first` as they lie there, as many as `into` holds.
    fn read_slots(&self, file: &mut File, first: u32, into: &mut [u8]) -> Result<()> {
        file.seek(SeekFrom::Start(self.at(first.into())))
            .and_then(|_| file.read_exact(into))
            .map_err(io_err(&self.path))
    }

    /// What slot `index` holds, given its bytes in the file; `None` when it does not open.
    fn open_slot<'a>(&self, index: u32, bytes: &'a mut [u8]) -> Option<&'a [u8]> {
        match &self.seal {
            None => Some(bytes),
            Some(records) => records.open_in_place(u64::from(index) + 1, bytes),
        }
    }

    fn write(&self, index: u32, bytes: &[u8]) -> Result<()> {
        let sealed = self.seal.as_ref().map(|r| r.seal(u64::from(index) + 1, bytes)).transpose();
        let sealed = sealed.map_err(|e| io_err(&self.path)(e.into()))?;
        write_at(&self.path, self.at(index.into()), sealed.as_deref().unwrap_or(bytes))
    }

    /// Replaces the file by one with these slots.
    fn replace<'a>(
        dir: &Path,
        name: &str,
        scope: Option<&Scope>,
        header: &'a [u8],
        slots: impl Iterator<Item = &'a [u8]>,
    ) -> Result<()> {
        let path = dir.join(name);
        let parts = std::iter::once(header).chain(slots);
        let bytes = match scope {
            None => parts.flatten().copied().collect(),
            Some(scope) => (|| {
                let records = Records::create(scope, Kind::Vectors, &sealed_name(dir, name))?;
                let mut out = records.header().to_vec();
                for (part, number) in parts.zip(0..) {
                    out.extend(records.seal(number, part)?);
                }
                Ok(out)
            })()
            .map_err(|e: SealError| io_err(&path)(e.into()))?,
        };
        atomic_write(&path, &bytes, false)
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
    pub(crate) fn open(dir: &Path, scope: Option<&Scope>, space: Option<&VectorSpace>) -> Result<Option<VectorTable>> {
        let found = match Self::read_sides(dir, scope, space)? {
            Some(found) => found,
            None => {
                let Some(space) = space else { return Ok(None) };
                Self::write_fresh(dir, scope, space, 0, &[], &[])?;
                Self::read_sides(dir, scope, Some(space))?
                    .ok_or_else(|| StoreError::Other(format!("the vectors of {} cannot be read back", space.identity)))?
            }
        };
        let (rows, vectors, generation, space) = found;
        let count = rows.count()?.min(vectors.count()?);
        rows.cut(count)?;
        vectors.cut(count)?;
        let mut table = Table {
            slots: HashMap::new(),
            live: Vec::with_capacity(count as usize),
            removed: false,
        };
        let mut all = vec![0; count as usize * rows.stride()];
        let mut file = File::open(&rows.path).map_err(io_err(&rows.path))?;
        rows.read_slots(&mut file, 0, &mut all)?;
        for (index, bytes) in (0..).zip(all.chunks_exact_mut(rows.stride())) {
            let row = rows.open_slot(index, bytes).filter(|row| row[32] == 1);
            table.live.push(row.is_some());
            let Some(row) = row else { continue };
            let hash = ContentHash::from_bytes(row[..32].try_into().expect("32 bytes"));
            let slot = Slot {
                index,
                orientation: row[33],
                pixels: row[34],
            };
            if let Some(earlier) = table.slots.insert(hash, slot) {
                // Only the latest of two live rows of one photo counts.
                table.live[earlier.index as usize] = false;
            }
        }
        let opened = VectorTable {
            dir: dir.to_path_buf(),
            rows,
            vectors,
            space,
            inner: RwLock::new(table),
        };
        let live = opened.len();
        let dead = count as usize - live;
        if dead > 0 && dead * 4 > count as usize {
            opened.compact(scope, generation + 1)?;
            // The files are new ones, sealed under other keys in an encrypted library.
            return Self::open(dir, scope, Some(&opened.space));
        }
        Ok(Some(opened))
    }

    /// Both files with the generation and the space they agree on; `None` when they do not, or
    /// are of another space than `space`.
    fn read_sides(
        dir: &Path,
        scope: Option<&Scope>,
        space: Option<&VectorSpace>,
    ) -> Result<Option<(Side, Side, u64, VectorSpace)>> {
        Ok(match (Side::read(dir, ROWS, scope)?, Side::read(dir, VECTORS, scope)?) {
            (Some((rows, g, s)), Some((vectors, h, t))) if g == h && s == t && space.is_none_or(|want| *want == s) => {
                Some((rows, vectors, g, s))
            }
            _ => None,
        })
    }

    /// Writes both files anew with the vectors that are live, in their order. One that does not
    /// open is left out.
    fn compact(&self, scope: Option<&Scope>, generation: u64) -> Result<()> {
        let mut kept: Vec<(ContentHash, Slot)> = self.read().slots.iter().map(|(h, s)| (h.clone(), *s)).collect();
        kept.sort_by_key(|(_, s)| s.index);
        let (mut rows, mut vectors) = (Vec::with_capacity(kept.len()), Vec::with_capacity(kept.len()));
        let mut file = File::open(&self.vectors.path).map_err(io_err(&self.vectors.path))?;
        let mut one = vec![0; self.vectors.stride()];
        for (hash, slot) in &kept {
            self.vectors.read_slots(&mut file, slot.index, &mut one)?;
            if let Some(vector) = self.vectors.open_slot(slot.index, &mut one) {
                vectors.push(vector.to_vec());
                rows.push(row(hash, slot.orientation, slot.pixels));
            }
        }
        drop(file);
        Self::write_fresh(&self.dir, scope, &self.space, generation, &rows, &vectors)
    }

    /// Replaces both files, the vectors first: a crash between the two
    /// renames leaves headers of two generations, which the next open does
    /// not mix.
    fn write_fresh(
        dir: &Path,
        scope: Option<&Scope>,
        space: &VectorSpace,
        generation: u64,
        rows: &[[u8; ROW as usize]],
        vectors: &[Vec<u8>],
    ) -> Result<()> {
        let head = |magic| header(magic, generation, space);
        let vectors = vectors.iter().map(Vec::as_slice);
        Side::replace(dir, VECTORS.0, scope, &head(VECTORS.1), vectors)?;
        Side::replace(dir, ROWS.0, scope, &head(ROWS.1), rows.iter().map(<[u8; _]>::as_slice))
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
        let mut table = self.write();
        if table.removed {
            return Err(StoreError::Other(format!(
                "the vectors of {} were removed",
                self.space.identity
            )));
        }
        if let Some(old) = table.slots.get(hash).copied() {
            self.mark(&mut table, old.index)?;
            table.slots.remove(hash);
        }
        let index = table.live.len() as u32;
        let bytes: Vec<u8> = vector.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.vectors.write(index, &bytes)?;
        self.rows.write(index, &row(hash, orientation, pixels))?;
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
        let mut table = self.write();
        if table.removed {
            return Ok(false);
        }
        let Some(slot) = table.slots.remove(hash) else {
            return Ok(false);
        };
        self.mark(&mut table, slot.index)?;
        Ok(true)
    }

    /// Clears the row of slot `index`, in place.
    fn mark(&self, table: &mut Table, index: u32) -> Result<()> {
        self.rows.write(index, &[0; ROW as usize])?;
        table.live[index as usize] = false;
        Ok(())
    }

    /// Calls `f` with each live slot of `slots` and its vector, in the order
    /// of the slots. A vector that is not of unit length, or does not open, is
    /// not given to `f` and is killed. Slots out of range are passed over.
    pub fn scan(&self, slots: &[u32], mut f: impl FnMut(u32, &[f32])) -> Result<()> {
        let mut wanted = slots.to_vec();
        wanted.sort_unstable();
        wanted.dedup();
        let dim = usize::from(self.space.dim);
        let stride = self.vectors.stride();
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
            let mut file = File::open(&self.vectors.path).map_err(io_err(&self.vectors.path))?;
            let mut buffer = Vec::new();
            let mut vector = vec![0f32; dim];
            let mut i = 0;
            while i < wanted.len() {
                // One read for the run of wanted slots that fits in a chunk.
                let first = wanted[i];
                let mut last = first;
                let mut j = i + 1;
                while j < wanted.len() && (wanted[j] - first + 1) as usize * stride <= CHUNK {
                    last = wanted[j];
                    j += 1;
                }
                buffer.resize(((last - first) as usize + 1) * stride, 0);
                self.vectors.read_slots(&mut file, first, &mut buffer)?;
                for &slot in &wanted[i..j] {
                    let at = (slot - first) as usize * stride;
                    let Some(bytes) = self.vectors.open_slot(slot, &mut buffer[at..at + stride]) else {
                        bad.push(slot);
                        continue;
                    };
                    for (v, b) in vector.iter_mut().zip(bytes.as_chunks::<4>().0) {
                        *v = f32::from_le_bytes(*b);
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
                    self.mark(&mut table, slot)?;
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

fn row(hash: &ContentHash, orientation: u8, pixels: u8) -> [u8; ROW as usize] {
    let mut row = [0; ROW as usize];
    row[..32].copy_from_slice(&hash.to_bytes());
    row[32..35].copy_from_slice(&[1, orientation, pixels]);
    row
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
    pub(crate) fn get(
        &self,
        root: &Path,
        lib: &LibraryId,
        scope: Option<&Scope>,
        space: &VectorSpace,
    ) -> Result<Arc<VectorTable>> {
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
        let table = Arc::new(VectorTable::open(&dir, scope, Some(space))?.expect("opened with a space"));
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
    pub(crate) fn kill_everywhere(&self, root: &Path, lib: &LibraryId, scope: Option<&Scope>, hash: &ContentHash) -> Result<u32> {
        let mut killed = 0;
        for identity in Self::identities(root)? {
            let key = (lib.clone(), identity.clone());
            let open = self.lock().get(&key).cloned();
            let table = match open {
                Some(table) => table,
                None => {
                    let dir = root.join(format!("{FOLDER_PREFIX}{identity}"));
                    let Some(table) = VectorTable::open(&dir, scope, None)? else {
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
