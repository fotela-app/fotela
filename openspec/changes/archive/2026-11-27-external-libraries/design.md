# Design

## Context

`BlobStore` hands out opaque `Locator`s; the plain store's are paths chosen by the naming rule. In an external library the name and date in the path are the user's, not fotela's, so the naming rule does not apply, and nothing may be written there.

What the design document and the code already settle (read 2026-11-27):

- **Sidecar v1 fits an external blob unchanged.** `BlobEntry` (`fotela-protocol/src/sidecar.rs`) is role, content hash, size, mime, locator, original name; nothing but the opaque locator is about where the file is.
- **Locator form** `x:<root number>:<relative path>` (design 4.2), known only to the store.
- **Sidecar key** `by-id/<asset_id>.json` under `meta/<slug>/assets/` (design 4.4): the user renames and moves files, so the key cannot follow the path.
- **`Capabilities { writable, deletable }`** exists in `fotela-store/src/lib.rs`; nothing calls it yet.
- **The root's absolute path is in `library.json`** (design 4.2, 5.1). `LibraryDoc` has no such field today.
- `Instance` and `Viewer` hold a concrete `PlainStore` (`instance.rs`, `view.rs`), and `BlobStore::capabilities` takes no library. Choosing a blob store per library is work the first task list did not have.
- The importer copies every file into staging to hash it (`BlobStore::stage`). A scan cannot: it hashes the file where it is.
- `import` does not consult the `purged` table today (only `repair --adopt-orphans` does). Scan does, because a purged external file is still in the folder.

## Goals / Non-Goals

**Goals:**

- Plan P1's criterion: byte-for-byte unchanged folder.
- The layers above the store learn that a library is external only through `Capabilities`; the one exception is `scan`, which is the importer of an external library and so is about nothing else.

**Non-Goals:**

- External libraries in encrypted mode (D14: not supported).
- Watching an external folder for changes (scan is run by hand or a timer; `watch-folder-import` is for imports).
- Writing anything into the folder, including sidecar files next to pictures.
- Pairing a Live Photo's two files in an external library: each file is one asset. `merge-assets` can join them later.
- More than one root folder per library.

## Decisions

Settled by the user on 2026-11-27 unless marked "leader".

**1. Truth for an external library is the folder plus `meta/<slug>/`.** fotela owns only the second.

**2. Identity is content.** The content hash is computed as for imported assets, so the same picture imported elsewhere is recognisably the same.

**3. No file-system watching here.** `scan` is explicit and idempotent.

**4. `scan` is the importer of an external library, and may rewrite an existing sidecar when a file moved.** It changes only the blob's `locator` and `original_name`; never `asset_id`, hashes, size, mime or `exif`. This is the third place that rewrites a sidecar, after `reextract` and `merge`; like `reextract` it goes through the `.importing` marker and `fotela_index::put_sidecar`. Reason: the locator is the only place the path is recorded, and a second file holding "the current path" would be a new durable format whose sidecar no longer told the truth.

**5. `library.json` gains an optional `external_root`** (absolute path, text). Absent means an internal library; `v` stays 1 (design 11: a new field needs no version bump). The root number in the locator is always `1`. Reason: design 5.1 already lists the field; one root is all D14 asks for. Changing machines means editing that one line.

**6. "Original missing" is the tag `original missing`**, added with the existing `tag.add` operation, actor `scan`, and removed with `tag.remove` when the content is found again. Reason: no format change, `rebuild` restores it from the journal without reading the folder, and people can filter on it; `takeout` set the precedent with `time zone unknown`.

**7. An unreachable folder stops the scan.** If the root is not a readable directory, or holds no file at all while the library has assets, `scan` fails with "library offline" (exit 2) and changes nothing. A folder that really was emptied is accepted with `--accept-empty`. Reason: an unmounted disk looks like an empty folder, and tagging every asset missing would be wrong and noisy.

**8. A first scan commits per file and continues when run again.** Each new asset's sidecar is its commit point, as in import. What has been hashed is remembered so that the next run does not hash it again (decision 11). The report is a summary at the end, like import's.

**9. A blob store per library, inside `fotela-store`** (leader). A new `Stores` type owns the `PlainStore` and one `ExternalStore` per external library and implements `BlobStore` (routing on the library argument), `MetaStore` and `DerivedStore` (always the plain store). `BlobStore::capabilities` gains the library argument. `Instance` and `Viewer` hold `Stores` instead of `PlainStore`; their callers do not change. Reason: every `BlobStore` method that touches a blob already names its library, so routing costs the upper layers nothing, and they still never see a path.

**10. Paths are kept as the file system gives them** (leader). The relative path in the locator is UTF-8 with `/`, not NFC-normalised: the locator has to open the file, and on Linux a normalised name is a different file. Design 4.2 says "NFC"; that line is corrected in the docs task. A name that is not UTF-8 is reported and left out. Dot-files and dot-folders are skipped and symbolic links are not followed, as in import.

**11. What scan has hashed is a cache in the index** (leader): table `external_seen (library_id, locator, size, modified_ns, content_hash)`, left out of the canonical dump, empty after a rebuild. A file whose size and modification time are as remembered is not hashed again; `scan --full` ignores the cache. `SCHEMA_VERSION` becomes 3 (`merge-assets` took 2), so existing indexes rebuild themselves at the next start. Reason: without it an interrupted first scan of 100 GB would hash everything again, and so would every later scan. It is a cache: losing it costs one full hashing run, and a file changed without its size or time changing is found by `scan --full` and by `verify --full`.

**12. How a rescan decides** (leader). After the whole folder has been walked, for every blob the library knows:

| What the walk found | Result |
| --- | --- |
| its content at its recorded path | nothing; the tag is removed if it was there |
| its content only at other paths | moved: the sidecar is rewritten to the first of them in order; the tag is removed if it was there |
| its content nowhere | the asset is tagged `original missing` (once) |

The tag belongs to the asset, and since `merge-assets` an asset can have two files (a picture and its video, joined by `fotela merge` or `repair --pair-live-photos`, which work in an external library as anywhere: they write only `meta/`). An asset is tagged when the content of any of its files is nowhere, and the tag is removed only when every one of them is found; a move is still followed file by file.

Content the library does not know becomes a new asset, unless its hash is in `purged` (then it is skipped and listed). So a file edited in place is a new asset and the old one is tagged, and a second copy of a known file is a duplicate, not an asset. If any file or folder could not be read during the walk, nothing is tagged missing in that run and the report says so: an unreadable folder is not evidence of absence.

**13. Deleting only hides** (leader). `import`, `repair --adopt-orphans` and anything else that writes blobs refuse a library whose store is not writable. A purge removes the sidecar and records the content hashes as it does everywhere, and skips the blob deletion where the store is not deletable, live and in replay. The file stays, and scan does not bring it back because its hash is in `purged`.

**14. An asset tagged `original missing` serves no original and gets no new thumbnail** (leader). After an edit in place the old asset's locator names a file with other content; serving it under the old content hash would be wrong. A thumbnail already cached is still shown (it is keyed by the old content hash, so it is the right picture). Between two scans fotela believes the last one; that is stated in the docs.

**15. `verify` on an external library** (leader): no orphan pass (a file the scan has not seen is not an orphan); a listed file that is gone is `external-missing`, one whose size or (when hashed) content differs is `external-changed`; an unreachable root is one `library-offline` warning and the file checks are skipped.

## Risks / Trade-offs

- A scan trusts size and modification time between full runs. Stated; `--full` is the remedy.
- The tag can be removed by hand; the next scan puts it back.
- `SCHEMA_VERSION` 3 makes every existing index rebuild once (17.5 s per 100,000 assets measured).
- `library.json` with `external_root` read by an older build would be taken for an internal library with no originals. There is no released older build.

## Briefs

| NN | Brief | Tier | Depends on |
| --- | --- | --- | --- |
| 01 | `external_root` in `library.json` | leader | none |
| 02 | `ExternalStore` | sonnet | none |
| 03 | `Stores`: a blob store per library | sonnet | 01, 02 |
| 04 | Index: what scan has seen | leader | 01 |
| 05 | Core on `Stores`; creating an external library | leader | 03 |
| 06 | Scan, first run | leader | 04, 05 |
| 07 | Scan again: moved, changed, vanished, back | leader | 06 |
| 08 | Command line | sonnet | 07, 09 |
| 09 | `verify` findings | sonnet | 06 |
| 10 | Purge never deletes; rebuild without the folder | leader | 06 |
| 11 | No original for an asset that lost its file | sonnet | 06 |
| 12 | Crash cases for scan | leader | 08, 09 |
