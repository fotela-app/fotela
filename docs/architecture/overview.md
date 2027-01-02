---
title: Overview
status: current
last_reviewed: 2027-01-01
applies_to: [crates/, web/]
---

# Overview

Two things are the truth: the originals (`originals/<slug>/YYYY/MM/<time>-<hash8>.<ext>`) and the files under `meta/<slug>/` (one JSON sidecar per asset, plus a JSON Lines journal). Everything else, `db/index.db` and `derived/`, is a cache that can be deleted and comes back.

- **Sidecar**: facts read from the file, written only by the importer (`import`, and `scan` for an external library). An asset exists once its sidecar is renamed into place; that rename is the commit point. `repair --adopt-orphans` also writes new sidecars; the only thing that rewrites an existing one is `fotela reextract` (`fotela-core/src/reextract.rs`, design §21), which rewrites the `exif` section of sidecars from an older `EXTRACTOR_VERSION` and is allowed to change only the fields `may_change` names for that bump; anything else is held and listed. A merge (`fotela-core/src/merge.rs`, design §23) rewrites two: the kept asset's sidecar gains the absorbed asset's blob as `live_video`, and the absorbed asset's sidecar becomes the stub `{v, asset_id, merged_into}`. It writes no journal record and rebuilds the index instead of patching it. `scan` rewrites the sidecar of an asset whose file moved inside an external library, changing only that blob's `locator` and `original_name`.
- **Journal**: everything a person decides (tags, albums, favourites, field edits, trash, purge), append-only, in sealed segments chained by hash.
- **Index**: SQLite, a deterministic function of sidecars + journal. There are no migrations; a schema change bumps `SCHEMA_VERSION` (now 23) and the index is rebuilt. Caches outside the canonical dump: `external_seen`, `watch_seen`, `watch_baseline`, `asset_place` and `asset_landmark` (see [place names](place-names.md)), `face_match` (see [faces](faces.md#matches)), and the changes feed's `feed_head`/`feed_change`/`feed_open` (`feed.rs`, design §31): `put_sidecar` and `apply_record` stamp each asset and album they touch; besides them only storing and removing place names stamps.

`fotela-protocol` (formats, no IO) ← `fotela-store`, `fotela-media`, `fotela-index` ← `fotela-core` ← `fotela` (CLI and HTTP). `fotela-sources` reads a library out of another photo service (see [import-sources](import-sources.md)): it depends on `fotela-protocol` and on no other crate of fotela, and `fotela-core` depends on it. `fotela-raw` is a separate program that depends on `rawler` (LGPL-2.1); nothing else may depend on `rawler`, and `deny.toml` enforces it. `fotela-faces` and `fotela-search` are others, the only crates that may depend on the neural-network runtime `tract-onnx` (see [faces](faces.md) and [search](search.md)).

- Code above `fotela-store` never sees a path inside the data directory. It gets opaque `Locator`s and `SidecarKey`s from `BlobStore` / `MetaStore` and hands them back unparsed. This is what will let an encrypted store and read-only external libraries reuse the upper layers. Thumbnails go through `DerivedStore`.
- A sidecar becomes rows only through `fotela_index::put_sidecar`; a journal record changes rows only through `fotela_index::apply_record`. Live import, live operations, startup replay and full rebuild all call these two. Bypass them and "live index == rebuilt index" stops holding; the `equivalence` test catches it.
- Write order on import is fixed: content flushed in staging → renamed to its final path → sidecar → index. Every crash point is then either self-healing on the next start or reported by `verify`. `crates/fotela/tests/crash.rs` kills the real binary at each `FOTELA_FAILPOINT`.

This is the design: P0 is built, and the sections after §15 describe what was built on top of it.

- Matching plan: the maintainer's `plan.md`, which is not published. "Why it is done this way" is
  in the plan; this document only cites its decision numbers (D1–D24) and does not repeat the
  arguments.
- This document answers "how exactly it is done": the architecture of the whole system in
  outline, and the interfaces and formats that cannot change (§11). Where a feature has its own
  file in this folder (serving, accounts, uploads, backup, …), the section number there is the
  one cited in code.
- State: what has been built and what has not is in each feature's own file, under "not done, not verified". The changes to v0.1 made while building P0 are
  listed in §0.1.

---

## 0. Premises and assumptions

All eight of the following were confirmed on 2026-11-25. Sections that depend on them are marked
[A*n*].

| Id | Assumption | Source | Sections affected |
|---|---|---|---|
| A1 | The plaintext mode's on-disk layout is a folder tree by year and month, with file names made by the program | D12 | 3, 5 |
| A2 | The mode belongs to the instance, is chosen at `init`, and cannot be switched in place | D1 | 2, 4 |
| A3 | Both modes support read-only external libraries (until 2026-12-25 only the plaintext one) | D14 | 4 |
| A4 | Encrypted mode uses SQLite3 Multiple Ciphers, which is in every build (until 2026-12-24 the choice was SQLCipher, behind a cargo feature) | D13 | 7, Appendix A |
| A5 | Encrypted mode is unlocked by hand at every start, and the passphrase is never written to disk | D8 | Appendix A |
| A6 | Backups pushed to a remote are encrypted by default | D11 | 10 |
| A7 | Deduplication is within a library | plan §3.3 | 3, 6 |
| A8 | LGPL dependencies go through dynamic libraries and helper processes | D16 | 9 |

This document **changes three things** compared with plan v1.3, and they have been carried back
into the plan:

1. The database went back from "one file per library" to **a single database file**. The reason
   is in §7.1.
2. A file whose capture time cannot be read is named only by its content hash, not by the import
   time. The reason is in §5.2.
3. The nonce layout of the encrypted container was changed to match the existing STREAM
   implementation. See Appendix A.2.

### 0.1 Changes to v0.1 made while building P0

While writing the code, a few places in v0.1 turned out to need changes or additions. Those that
belong to the on-disk format (the first five) were fixed for good together with P0.

| # | Change | Reason | Sections |
|---|---|---|---|
| 1 | The sidecar's key keeps the original's whole file name: `x.heic` goes with `x.heic.json` | v0.1 dropped the extension, so two files of different types with the same second and the same hash prefix would share one sidecar | 4.4, 5.1 |
| 2 | A value the sidecar does not have is **left out**, and `null` is not written; top-level keys that are not known are kept as they are | Stable bytes need a clear rule; unknown keys are kept so that an older version that rewrites a sidecar does not lose a newer version's data | 5.3 |
| 3 | Latitude and longitude are stored to 1e-7 degrees, altitude to 0.1 metres | As above: floating-point numbers need a fixed way of being written | 5.3 |
| 4 | The fields `field.set` can change are fixed at four: `title`, `description`, `captured`, `gps`, with fixed value shapes (a fifth, `rating`, was added in `web-icloud-look`, 2026-12) | v0.1 did not say | 5.4 |
| 5 | The sequence for lengthening the hash prefix is fixed at 8, 12, 16, 24, 32, 64 digits (undated files start at 12) | v0.1 only went up to 16 digits | 5.2 |
| 6 | **Checkpoints are not built**; a rebuild always replays the journal from the start | Measured: a rebuild of 100,000 assets plus 1,000,000 records took 28.1 seconds (2026-11-27), within the one minute of §8.2, so checkpoints are not worth the second loading path they bring. Consider them again when a rebuild takes more than a minute | 5.4, 8.2 |
| 7 | Journal appends of P0 were **not group-flushed**; each operation was flushed on its own | P0 had only a command line and no concurrent writers. Since the server (§22) the writer thread's `Instance::submit_group` flushes a group of operations together; `Instance::submit` is its one-item case | 6.5 |
| 8 | The method signatures of the storage interface changed | Locators are per library, so reading and deleting need the library too; "put back" and "clear staging" were added | 4.3, 4.4 |
| 9 | P0 imports only an explicit list of types; TIFF and every maker's RAW other than DNG are skipped and listed in the report (DNG is recognised since §18) | These formats cannot be told apart by their file headers, and a wrong extension would stay in the path for good | 5.2 |
| 10 | The capture time with a time zone in videos is parsed by this project itself | The metadata library in use cannot read that field in files written by ffmpeg, and gives only the UTC container time | 5.2, 9 |
| 11 | `verify` reports a state that "the next start will repair by itself" as a warning, not an error | Otherwise running `verify` after a crash and before recovery would report a normal intermediate state as damaged data | 8.1 |
| 12 | The database has one more table, for aliases; the idempotency id table is per library | Merge stubs need a place to land; sequence numbers are per library | 7.2 |
| 13 | `status` does not show "the result of the last verification" | `verify` is read-only and has nowhere to record it | 8 |

---

## 1. Goals, and what is not done

**P0's goals** (plan §4): import 10,000 real photos; after the database is deleted, rebuild it
completely from disk; `verify` with zero errors; without starting this program, find and open
any original by year and month.

**Left out of P0**: the HTTP server, thumbnails, accounts, sharing, ML, the encryption
implementation, external libraries, watched folders. The server, thumbnails, accounts, external
libraries and watched folders have since been built (§16, §22, §24, §26, §27), and so have
shared albums, [faces](faces.md), [search](search.md) and [the encrypted mode](encrypted-mode.md),
whose format is a draft. The **interfaces and on-disk formats these features need were fixed for
good in P0**; see §11.

**Not done in the project as a whole**: E2EE (the server of an encrypted library reads the
photos while it runs), two-way sync. Keeping the originals of an encrypted library in an
S3-compatible storage is built and not switched on yet
([the encrypted mode](encrypted-mode.md#originals-in-a-storage)). The phone apps are a project of
their own (plan D4 and D19): device tokens, the upload routes and the version 1 interface (§28,
§30, §31) exist for them.

---

## 2. Overall architecture

```
              ┌────────────────────────────────────────────┐
              │ fotela (a single executable)               │
              │                                            │
  CLI ───────▶│  commands   import / verify / rebuild / …  │
  HTTP ──────▶│  API layer  axum (`serve`)                 │
              │      │                                     │
              │      ▼                                     │
              │  core layer import pipeline · journal ·    │
              │             rebuild · verification         │
              │      │            │             │          │
              │      ▼            ▼             ▼          │
              │  media        storage        index         │
              │  sniff types  BlobStore      SQLite        │
              │  read EXIF    MetaStore      (cache)       │
              └──────────────────┬─────────────────────────┘
                                 ▼
        disk: originals/ + meta/ (truth)   db/ + derived/ (cache)
```

**Three rules that run through the whole system**

1. **The truth is in two places only**: the original files, and the files under `meta/`. The
   database and `derived/` can be deleted whole at any time.
2. **Upper layers do not touch paths**. The core layer reads and writes only through the storage
   layer's interface, and gets opaque locators (§4.2). This is what lets the three kinds of
   storage, plaintext, encrypted and external library, share one set of upper-layer code.
3. **The write order is fixed**: the truth files first, the database after. Whatever state a
   crash leaves at any point is either repaired automatically or reported by `verify` (§6).

### 2.1 Crates

| crate | Job | Depends on |
|---|---|---|
| `fotela-protocol` | Every on-disk format and outward data structure: IDs, sidecars, journal records, version numbers. Does no IO | No internal dependency. Published on its own, as D7 says |
| `fotela-job` | The messages between fotela and a photo worker ([worker-protocol](../reference/worker-protocol.md)). Does no IO | Depends on `serde` alone and on no fotela crate, so that it can be used without the rest |
| `fotela-worker` | The photo worker: makes thumbnails, faces and vectors on another computer for several households, each in a process of its own ([its README](../../crates/fotela-worker/README.md), [how `serve` uses it](workers.md)) | `fotela-job` and media only, so that it can open no library (a test holds this) |
| `fotela-seal` | The encrypted mode's format: sealed files, their names and the keyring ([encrypted-format](../reference/encrypted-format.md)). All of its cryptography is here, so that it can be reviewed by itself. Does no IO | protocol |
| `fotela-store` | The `BlobStore` / `MetaStore` interfaces, the plaintext implementation, the read-only external library implementation, the backup tool's wrapper, and the encrypted implementation ([encrypted-mode](encrypted-mode.md)) | protocol, `fotela-seal` |
| `fotela-media` | Type sniffing, EXIF and video metadata extraction; decoding and scaling for thumbnails, with HEIC, DNG and video frames done by separate programs; calling the face and search helpers, here or on another computer over TLS; the client of a photo worker | protocol, `fotela-job` |
| `fotela-index` | SQLite schema, queries, and the two functions that turn a sidecar or a journal record into rows. There are no migrations: a schema change bumps `SCHEMA_VERSION` and the index is rebuilt | protocol |
| `fotela-sources` | Reading a library out of another photo service: the interface every source implements, and the sources; describes and hands over bytes, writes nothing ([import-sources](import-sources.md)) | protocol |
| `fotela-core` | The import pipeline, journal append and replay, rebuild, verification, GC | all of the above |
| `fotela` | The executable: CLI and the HTTP server | core |
| `fotela-raw` | The DNG developing helper process (D16), a program with no library, depends on `rawler` and `image`, not on `protocol` (§18) | none (depends on no crate of this project) |
| `fotela-faces` | The face helper process: finds faces and describes each as a vector, a program with no library, depends on `tract-onnx`; needs Rust 1.91 ([faces](faces.md)) | none (depends on no crate of this project) |
| `fotela-search` | The search helper process: describes photos and texts as vectors with the search model, installs and downloads its packs, and serves fotela on another computer (`--listen`); a program with no library, depends on `tract-onnx` ([search](search.md)) | none (`fotela-media` for its tests only) |

The executable is called `fotela`, and the crate prefix is `fotela-` (plan D18).

### 2.2 Concurrency model

- The storage and index layers are **blocking interfaces**. `serve`'s axum handlers call them through
  blocking threads (`spawn_blocking`), and do no file IO directly in the async runtime.
- The database: WAL mode, **one write connection** plus one read-only connection for the read side. Every
  write goes through the queue of one writer thread, so contention for SQLite's write lock is
  settled inside the process (this answers risk 5).
- The import pipeline after walking the directories, it works in
  batches. For each batch, N worker threads first do staging, hashing and metadata extraction in
  parallel, and then the calling thread writes to disk and to the database in a fixed order. Only
  one batch of files is processed at a time, so memory use does not depend on the library's
  size.
- One process and one lock on the data directory: writing commands take an exclusive lock, and
  `verify` / `status` take a shared lock (§29). While `serve` runs it holds the exclusive lock, and
  every write goes through its one writer thread (§22). The read side has one read-only
  connection behind a mutex, not a pool.

---

