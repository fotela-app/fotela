---
title: The storage layer
status: current
last_reviewed: 2026-12-26
applies_to: [crates/fotela-store/src/]
---

# The storage layer

## 4. Storage layer interface

Everything above `fotela-store` sees blobs and metadata mainly through the traits below (`crates/fotela-store/src/lib.rs`); the other ways in are the upload area (`UploadArea`), `Stores::find_original`, the backup's cut (`Stores::take_cut`) and `Stores::external` (for `scan` and `verify`). Three implementations exist: `PlainStore` (`plain.rs`), `SealedStore` (`sealed/`, [the encrypted mode](encrypted-mode.md)) and `ExternalStore` (`external.rs`, reads only). `fotela_store::Stores` (`stores.rs`) is what `Instance` and `Viewer` hold. A data directory is plaintext or encrypted as a whole, so a `Stores` has one `PlainStore` or one `SealedStore`, both behind the crate's own trait `Own`; with the first it sends the blobs of an external library to its `ExternalStore`, and with the second there are none. Each knows the libraries that were on disk when it was opened and those it created; a library created through another `Stores` on the same directory (the writer's, seen from `serve`'s reading side) is made known with `Stores::open_library`, which reads and writes nothing. No command makes or opens an encrypted data directory yet: `fotela-core` refuses one. In lease mode every method of either store that writes the truth checks the fence first and refuses with `StoreError::Fenced` once the lease is lost (§29.9).

### 4.1 Constraints all three implementations must meet

| | Plaintext (`PlainStore`) | Encrypted (`SealedStore`) | External library (`ExternalStore`) [A3] |
|---|---|---|---|
| Write | Supported | Supported | Not supported; returns `Unsupported` |
| Who decides the file name | The storage layer, by the rule in §5.2 | A keyed hash | The user's existing path |
| Read | Read the file directly | Decrypting stream | Read the file directly |
| Range read | File offset | Decrypt by block | File offset |
| List | Walk the directory | Walk the directory | Walk the user's folder |
| Delete | Delete the file | Delete the file | Not supported; returns `Unsupported`. A purge removes the sidecar and leaves the file (§24) |

### 4.2 Locators

A locator is a string that the storage layer gives to the upper layers. The upper layers do only three things with it: store it in a sidecar, store it in the database, and hand it back to the storage layer unchanged. **The upper layers do not parse it, and do not build one.**

The internal form (only the storage layer knows it):

| Implementation | Form | Example |
|---|---|---|
| Plaintext | `p:` + relative path inside the library | `p:2019/06/20190612-083100-ab12cd34.heic` |
| Encrypted | `e:` + blob_id | `e:9f3c…` |
| External library | `x:` + root folder number + `:` + relative path | `x:1:Trips/2019/IMG_1234.HEIC` |

Relative paths always use `/` and are UTF-8. The paths of a plaintext library are names fotela gives itself, and are ASCII only. **The relative paths of an external library are recorded exactly as the file system gives them, with no NFC normalisation**, because a locator must open the same file again, and on Linux the normalised name is a different file. The absolute path of an external library's root folder is recorded in `library.json` as `external_root`, so after a move to another machine only that one place changes. The root folder number is always `1`.

### 4.3 BlobStore

A write has two steps, because the file name depends on the content (the capture time is known only after the file is parsed):

```rust
pub trait BlobStore: Send + Sync {
    /// Step 1: stream the source data into the staging area, and compute content_hash at the same time.
    /// The staging area is on the same file system as the final location.
    fn stage(&self, lib: &LibraryId, src: &mut dyn Read) -> Result<Staged>;

    /// Read the staged data back, to sniff the type and extract metadata.
    fn open_staged(&self, staged: &Staged) -> Result<Box<dyn BlobRead>>;   // BlobRead: Read + Seek, and the open file itself where its bytes are the original's

    /// Flush the content of a batch of staged files to disk. Must be called before commit, see §6.2.
    fn sync_staged(&self, staged: &[&Staged]) -> Result<()>;

    /// Step 2: name the staged data and move it to its final location. Atomic; never overwrites an existing file.
    /// What happens when the target already exists: see "Name clashes" below.
    fn commit(&self, lib: &LibraryId, staged: Staged, name: &NameHint) -> Result<Committed>;

    /// Put the staged data back at a locator that was issued before, overwriting what is there now.
    /// Used only to restore a missing or damaged blob (2b in §6.2).
    fn restore(&self, lib: &LibraryId, staged: Staged, loc: &Locator) -> Result<()>;

    /// Give up the staged data. It is also cleaned up automatically when Staged is dropped.
    fn discard(&self, staged: Staged) -> Result<()>;

    fn open(&self, lib: &LibraryId, loc: &Locator) -> Result<Box<dyn BlobRead>>;
    fn stat(&self, lib: &LibraryId, loc: &Locator) -> Result<Option<BlobStat>>;   // None means it does not exist
    fn delete(&self, lib: &LibraryId, loc: &Locator) -> Result<()>;               // already gone is not an error
    fn list(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<Locator>> + '_>>;

    /// Flush to disk the directory entries added or removed since the last call. The import pipeline calls it once per batch, see §6.2.
    fn sync_dirs(&self, lib: &LibraryId) -> Result<()>;

    /// Clear what interrupted writes left in the staging area. The writer calls it once, at start.
    /// Uploads (`u-` files, §30) are kept: they survive a restart.
    fn clear_staging(&self, lib: &LibraryId) -> Result<()>;

    fn capabilities(&self, lib: &LibraryId) -> Capabilities;         // can this library be written to and deleted from (no external library can)
}

pub struct NameHint {
    pub captured: Option<LocalDateTime>,   // see §5.2; None means it goes into undated/
    pub ext: &'static str,                 // the canonical extension, decided by type sniffing
    pub stem_of: Option<Locator>,          // a Live Photo's video: the same name as the main picture
    pub purged: u32,                       // how often this library purged this content before; the plaintext store does not use it
}
```

- `Staged` exposes `content_hash()` and `len()`; its content is read back through `open_staged`. In the encrypted implementation the staging area already holds ciphertext, and `open_staged` returns a decrypting stream; the upper layers see no difference. `UploadArea::stage` makes a `Staged` in the same way (`stage_in`, `waiting.rs`, for both) beside the writer, for [the importer from another photo service](import-sources.md).
- The standard library is enough for the "never overwrite" of `commit`: first create a hard link (this fails when the target exists), then delete the staged file. When the file system does not support hard links (exFAT, some network drives), it falls back to "check, then rename". There is no race in that, because only one writer runs at a time.
- The encrypted implementation ignores the date in `NameHint` and names files only by a keyed hash. Its `sync_staged` does nothing: the bytes that are kept are sealed anew in `commit`, which flushes them itself before they get their name.
- **Name clashes**: when `commit` finds a file already at the target path, it reads that file and computes its content hash.
  - Same as the staged file → return the existing locator in a `Committed` with `already_present: true`; the staged data is dropped.
  - Different, and this is the primary blob → the hash prefixes really clashed; retry with a longer prefix, by rule 3 of §5.2.
  - Different, and this is a non-primary blob that borrows the main picture's file name → append its own hash prefix after the stem and retry, also making it longer step by step.
- Because content reaches the disk first and is renamed after (§6.2), a half-written file never appears at a final path. So "an existing file with different content" can only be a real name clash.

### 4.4 MetaStore

```rust
pub trait MetaStore: Send + Sync {
    // Sidecars: the key is fixed when the asset is created and never changes after that. Writes are atomic (temporary file + fsync + rename).
    fn sidecar_key(&self, lib: &LibraryId, primary: &Locator, asset: &AssetId) -> Result<SidecarKey>;
    fn put_sidecar(&self, lib: &LibraryId, key: &SidecarKey, bytes: &[u8]) -> Result<()>;
    fn get_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<Option<Vec<u8>>>;
    fn delete_sidecar(&self, lib: &LibraryId, key: &SidecarKey) -> Result<()>;
    fn list_sidecars(&self, lib: &LibraryId) -> Result<Box<dyn Iterator<Item = Result<SidecarKey>> + '_>>;   // sorted by key

    // Journal: append only. The sequence number comes from the position: the n-th record appended has sequence number n.
    /// Cut off the torn tail a crash left, and clear temporary files. Only the writer calls it, at start. Returns the number of bytes cut off.
    fn journal_recover(&self, lib: &LibraryId) -> Result<u64>;
    fn journal_info(&self, lib: &LibraryId) -> Result<JournalInfo>;      // the last sequence number, the segments, the size of the current segment
    /// When it returns, the records are on disk. Returns the sequence number of the last record written.
    fn journal_append(&self, lib: &LibraryId, records: &[Vec<u8>]) -> Result<u64>;
    /// The records whose sequence number is not less than from_seq. A torn line at the end of the current segment is not returned.
    fn journal_read(&self, lib: &LibraryId, from_seq: u64) -> Result<Box<dyn Iterator<Item = Result<JournalEntry>> + '_>>;
    fn journal_seal_segment(&self, lib: &LibraryId) -> Result<()>;       // an empty segment is not sealed
    /// One segment for a check: its lines, whether a torn record follows them, and the hash of the file that the next header names.
    fn journal_segment(&self, lib: &LibraryId, name: &str) -> Result<Option<SegmentText>>;

    // Library documents, the instance document, import markers and so on: whole files, read and written atomically.
    fn put_doc(&self, scope: &DocScope, name: &str, bytes: &[u8]) -> Result<()>;
    fn get_doc(&self, scope: &DocScope, name: &str) -> Result<Option<Vec<u8>>>;
    fn delete_doc(&self, scope: &DocScope, name: &str) -> Result<()>;
    /// The documents directly inside `folder`, each as "<folder>/<file>", sorted; hidden names and sub-folders left out.
    fn list_docs(&self, scope: &DocScope, folder: &str) -> Result<Vec<String>>;
}
```

`DocScope` says where a document lives: `Instance` (the data directory itself), `Library(id)` (`meta/<slug>/`), or `System` (`meta/system/`: truth that belongs to the whole data directory, such as the account document, §27).

The storage layer writes segment headers itself (the format is in §5.4 and defined in `fotela-protocol`). The upper layers deal only with records.

`SidecarKey`, like a locator, is opaque to the upper layers. The storage layer gives it out when the asset is created, and **it never changes after that**:

| Implementation | Where the sidecar goes |
|---|---|
| Plaintext | A mirror of the primary blob's path at creation, with the whole file name kept: `2019/06/x.heic` → `meta/<slug>/assets/2019/06/x.heic.json` |
| Encrypted | By the primary blob's blob_id |
| External library | By `asset_id`: `meta/<slug>/assets/by-id/<asset_id>.json`. Users rename and move files, so the key cannot follow the path |

**The sidecars of an external library go under fotela's own `meta/`. Nothing is written into the user's folder.**

**DerivedStore.** Thumbnails and the faces found on a photo go through a third trait, `DerivedStore`: `put_derived`, `get_derived` and `remove_derived` (every kind of one hash, for a purge), addressed by a library, a `kind` and the content hash of the blob they come from, `has_derived` (whether there is one, without reading it), `derived_kinds` (the kinds of a prefix and how many entries each has) and `remove_derived_kinds` (every entry of the kinds whose name starts with a prefix, `faces-` for `fotela faces clear`; a symbolic link is never followed). It is a cache: nothing in it is flushed, and everything can be deleted and is made again on demand. `PlainStore` keeps it under `derived/` in the cache folder (§29.3).

**VectorStore.** Search vectors go through a fourth trait (`vectors.rs`): `vectors(lib, space)` gives the one `VectorTable` of a library and a `VectorSpace` (a model identity and a vector length), opened once per process and kept (a `Viewer` made beside an `Instance` shares the instance's tables through `Stores::share_vectors_with`, so a purge on the writer thread and a search or an append through the viewer see one table); `vector_spaces` lists the identities a library has tables of, and `remove_vector_space` removes one (a model switch, `fotela search clear`). A table is two files under `derived/<slug>/vectors-<identity>/`: `rows` (a 64-byte header, then 36 bytes a slot: the content hash, a live byte, the orientation and the pixel version) and `vectors` (the same header, then the vectors as little-endian `f32`). An append writes the vector and then the row, which is the commit point; a kill clears the live byte in place; a scan reads the slots asked for in chunks of 4 MB under the read lock, with no mmap (`unsafe` is forbidden). At open a torn tail is cut off, and the files are rewritten without their dead rows when more than a quarter are dead, both headers taking the next generation, so that a rewrite cut short gives headers that disagree and a table started afresh rather than a mixed one. A vector that is not of unit length (the zeros a power cut can leave) is never scanned and is killed, so it is made again. `remove_derived` kills the photo's vector in every table of the library, opening those not opened yet, so a purge leaves none, also one appended while it ran. Nothing is flushed: it is a cache like the thumbnails. `SearchFolder` (`search_folder.rs`) is `db/models/` in the cache folder: the search helper installs its packs there (it is handed the path as its `--models` and nothing else reads it), and `settings.json` holds the search settings, written whole and readable by its owner only.

---

### 4.5 The client for S3-compatible storage

`fotela_store::s3` (`crates/fotela-store/src/s3/`) makes the few S3 requests that keeping originals in such a storage takes. The encrypted store can keep originals there ([the encrypted mode](encrypted-mode.md#originals-in-a-storage)). Without `[originals]` in `config.toml`, only `fotela originals check` and a restore or a copy into a storage make a `Client`: fotela connects to nothing by default.

- **Addresses.** `https://` only, except to the computer fotela runs on, and TLS 1.3 only: `ureq` would also speak 1.2, so the client leaves out its ciphers. The certificate is checked against the system's own store. A redirect is an error and is not followed. Names have letters, digits, `-`, `.` and `_`, and every one is under the folder that was set.
- **Writing never replaces.** `put_new` asks with `If-None-Match: *` and answers `Put::AlreadyThere` when the name is taken. A file over 64 MiB goes in parts and shows only once it is whole. The SHA-256 of what is sent is part of the signed request.
- **A `Fault` says whose fault it is.** After `Unreachable` nobody knows whether the request was done, so the caller has to look. `Refused` stays so when asked again. `Local` is a file here that could not be read. `Missing` is a missing file only; a missing bucket is `Refused`.
- **It waits only so long**: 30 seconds to connect, 60 without a byte, five minutes for an answer. Only a part of a large file is sent again, at most three times in all.

"S3-compatible" promises little, so `s3::check` asks a storage all of it. What the design relies on is needed (`Grade::Bad` without it), above all that nothing is replaced and that a file whose digest does not fit is refused. Of three servers tried on 2026-12-26, on one computer and without TLS, versitygw did everything, rclone's kept a file whose digest did not fit, and Garage 2.1.0 replaced a file it was asked not to replace, so originals can be kept in the first only. `s3::pretend` is a storage for tests that checks signatures and fails on demand; other crates get it with the feature `conformance`.
