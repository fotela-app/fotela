# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Design reviewed 2026-11-27: the format question is answered and the user settled the open questions (see design.md). Briefs are in `briefs/`. Implemented 2026-11-27 on branch `external-libraries`.

## Why

D14: in plaintext mode a library can be an existing folder indexed in place, never copied, moved or written to. P0 left room for it: the locator's `x:` form and `Capabilities` (design 10). Plan P1's criterion: mount an existing photo folder as an external library; the folder is byte for byte the same before and after indexing.

## What Changes

- `fotela library create <slug> --external <dir>`: a library whose originals stay where they are. Its sidecars and journal live under fotela's own `meta/<slug>/`.
- `ExternalStore` implements the read-only part of `BlobStore`; its locators are opaque to the layers above like any other.
- `fotela scan --library <slug> [--full] [--accept-empty]`: indexes new files, recognises a moved or renamed file by content (the asset and what a person decided follow it), treats changed content as a new asset and marks the old one "original missing" with its metadata kept (plan 3.16).
- Deleting an asset of an external library only hides it (`asset.trash`); purge never removes a file there.
- `verify` reports missing and changed files of an external library as findings of their own kind.

Out of scope:

- External libraries in encrypted mode (D14: not supported).
- Watching an external folder for changes (scan is run by hand or a timer; `watch-folder-import` is for imports).
- Writing anything into the folder, including sidecar files next to pictures.

design.md section 11 (the frozen on-disk format): not changed. The sidecar of an external asset is the v1 sidecar as it is; the `x:` locator form and the `by-id` sidecar key are the ones design 4.2 and 4.4 reserved; `library.json` gains one optional field, `external_root`, without a version bump.

Decided by the user on 2026-11-27 (standing rules this comes near):

- `scan` is the importer of an external library and may rewrite an existing sidecar when a file moved, changing only the blob's `locator` and `original_name`.
- "Original missing" is the tag `original missing`, recorded with the existing `tag.add` / `tag.remove` operations, actor `scan`. No new journal operation.
- An unreachable folder stops the scan ("library offline") and marks nothing.
- A first scan commits per file and continues when run again.

## Capabilities

### New Capabilities

- `external-library`: indexing a folder of photos where it is, without changing it.

## Impact

- `fotela-protocol`: `LibraryDoc.external_root`.
- `fotela-store`: `ExternalStore`, `Stores` (a blob store per library), `Capabilities` per library; the conformance suite's read-only half.
- `fotela-index`: a cache table of what scan has hashed; `SCHEMA_VERSION` 3.
- `fotela-core`: scan, move detection; `verify`; purge; the viewer.
- `crates/fotela/src/main.rs`: `library create --external`, `scan`.
- design 4, 5.3, 8.1.
