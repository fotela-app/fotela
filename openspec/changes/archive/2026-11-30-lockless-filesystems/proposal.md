# Proposal

> Written 2026-11-29 from `docs/plans/2026-11-29-lockless-filesystems.md` (v3, not published), which answers the two reviews beside it. Where this change and the plan differ, the plan's decision is taken unless `design.md` says why not. Approved by the user on 2026-11-29 with four changes to the plan, recorded in `design.md` D11: the default is `auto`, the probe runs only off a local disk, signals use tokio's `signal` feature, and `rustix` is a new direct dependency. The first run builds phase 0's script, phase A and phase C; the lease (phase B) waits for phase 0's measurements.

## Why

fotela keeps one writer per data directory with an exclusive `flock` on `LOCK`, held from `Instance::open` until the process exits. That works on a local disk. It stops working when the data directory is on a filesystem whose locks are absent, ignored or unreliable (NFS without `lockd`, NFSv3 mounted `nolock`, a reconnect that loses the lock): a second process does not get a clean error, it becomes a second writer. Two writers can append to one journal segment (`O_APPEND` is not atomic across NFS clients), import into the same staging directory and rewrite the same sidecar. The index is also unsafe there: SQLite with WAL must not live on a network filesystem. So a data directory on a NAS is not supported today.

The user's scope (2026-11-29): one data directory that can live on more than one kind of filesystem, remote and local. Begin with one, add others later. Local block devices already work with `flock`. The first new target is NFS (v3/v4) with the Linux client; SMB/CIFS is the second.

## What Changes

- **Phase 0 measurement** on the real NFS target before the lease is built: `flock`, `create_new` and `rename` across two clients, `fsync`, and whether the mount is FUSE. The answers go into `docs/design.md` §29.
- **Lock modes.** `FOTELA_LOCK=flock|lease|auto` (default `auto`; local disks resolve to `flock`, so nothing changes there), and an undocumented `none` that warns at every start. `lease` also takes a best-effort `flock` on `LOCK`. `auto` resolves from the filesystem type at each open: local → `flock`, NFS and SMB/CIFS → `lease`, FUSE → refused. The resolved mode is written once to `.fotela-lock/mode`; a later open that asks for, or resolves to, a different mode is refused, and the message says how to accept the change.
- **Lease.** A directory of epoch records `.fotela-lock/lease.<N>`, each created with `create_new` and rewritten only by `rename`. A record is stale when at least three samples of its bytes, spread over the lease lifetime (TTL, 60 s) on the local monotonic clock, are identical; empty, torn and unreadable records are stale the same way, after TTL. A failed or slow sample restarts the observation; three restarts end the open. A released record is taken at once. A heartbeat thread refreshes every 20 s and looks for a higher epoch; a separate watchdog thread marks the lease lost when no heartbeat has succeeded for TTL/2.
- **Fence.** `PlainStore` checks the lost flag in every method that writes the truth, `journal_append` first among them. `watch/remove.rs` checks it before deleting a source file. A lost lease stops the writer, and `serve` shuts down and exits 1. There is no fallback mode and no re-acquire.
- **Release and signals.** On a clean exit, and on `SIGINT`/`SIGTERM`, the writer thread is stopped and joined first, then the record is marked released. While waiting on another holder, the open prints who it is waiting for and refreshes the line.
- **Local cache.** `FOTELA_CACHE` (default: the data directory, today's layout) holds `db/` and `derived/` under `<cache>/<instance_id>/`. The cache root's own filesystem type is checked; a network cache is refused before SQLite opens. SQLite keeps WAL; there is no network-SQLite mode.
- **Index epoch.** The cache records `db/lease_epoch`, the epoch whose session last completed recovery there. A new owner compares it with the previous record's `index_epoch` and rebuilds when they differ, so a second host, a restored snapshot or an interrupted recovery always rebuilds.
- **Readers.** In lease mode a read-only open writes a `reader` record and takes a shared best-effort `flock`; it runs no probe and no recovery, copies the previous `index_epoch` forward, and refuses when the index epoch does not match. Read-only commands exclude each other on a lease filesystem.
- **Probe.** At every exclusive open of a data directory that is not on a local disk, or in lease mode, in `fotela-store`: `create_new`, file `fsync`, `rename` over an existing file and directory `fsync`, in the data root, `meta/`, `originals/` and each existing `originals/<slug>/.staging` of a plain library. External libraries' folders are never touched. A directory `fsync` refused with `EINVAL`/`ENOTSUP` is a warning under `FOTELA_FS_CHECKS=warn` (the default) and fatal under `strict`; every other failure is fatal.
- **New dependencies.** `rustix` (direct, Unix only, `fs` feature; already in the tree through `tempfile`, licences already allowed) for `statfs`, approved 2026-11-29. For signals, tokio's `signal` feature (adds `signal-hook-registry`, MIT/Apache-2.0), approved 2026-11-29, added with phase B and installed in lease mode only.

Out of scope:

- FUSE mounts and object storage as the data directory; they need a `BlobStore`, not a lock mode.
- SMB/CIFS verification and tuning; it is the second target, after NFS.
- `verify` as a writer job, so readers would need no lease; a separate change.
- Two writers at once, clustering, shared caches, a distributed lock service.
- SQLite on a network filesystem.
- Windows and macOS NFS clients; Linux first.

design.md section 11: **not touched**. No change to original naming, sidecar v1, journal records and segment headers, existing ops or locator opacity. `.fotela-lock/` and the cache are state: never read as truth, never part of the canonical dump. `LOCK` keeps its meaning. `SCHEMA_VERSION` and `THUMB_VERSION` do not change.

## Capabilities

### New Capabilities

- `locking`: how a data directory is opened safely when the filesystem's locks are absent or unreliable, what the lease guarantees and costs, what the probe checks, and what a local index cache requires.

### Modified Capabilities

- `write-api`: "A running server is the only process using the data directory" now also holds on a lease filesystem, where the refusal may take up to one heartbeat interval and names the holder's host, process and start time.

## Impact

- `crates/fotela-core/src/lease.rs` (new): records, observation, acquire, heartbeat, watchdog, release, cleanup.
- `crates/fotela-core/src/instance.rs`: `DirLock` (modes, `.fotela-lock/mode`, best-effort `flock`), index epoch, index path from the cache.
- `crates/fotela-core/src/env.rs`, `view.rs`, `verify.rs`, `watch/remove.rs`, `writer.rs`.
- `crates/fotela-store/src/plain.rs`, `stores.rs`, `probe.rs` (new): fence, probe, cache root.
- `crates/fotela/src/main.rs`: `FOTELA_LOCK`, `FOTELA_CACHE`, `FOTELA_FS_CHECKS`, a lease TTL in `FOTELA_DEBUG_TUNING`, signals. `crates/fotela/src/serve.rs`: a task that watches the lost flag.
- `Cargo.toml`, `crates/fotela-store/Cargo.toml`: `rustix`; later tokio's `signal` feature. `deny.toml` unchanged.
- `crates/fotela/tests/`, `crates/fotela-core/tests/`: lease, probe, cache, reader, signal and loopback NFS tests; `scripts/test-nfs.sh`.
- `docs/design.md` §29 (Chinese), `HANDOFF.md`, `CLAUDE.md` (the rule "`serve` writes four things only" gains a fifth item, wording approved by the user 2026-11-29).
