# Design

The plan behind this design is `docs/plans/2026-11-29-lockless-filesystems.md` (v3, not published); its decisions L1–L10 are D1–D10 here. Where this design adds to the plan, it says so.

## Context

See `proposal.md` — Why. Verified in this tree:

- `LOCK` is `instance.rs:19`; `lock()` (`instance.rs:108`) takes it with `try_lock()` for an exclusive open (`Instance::open`, `:177`) and `try_lock_shared()` for a read-only one (`open_read_only`, `:201`), retrying for 250 ms before "in use". The lock is the only thing that stops two writers.
- Recovery rebuilds the index when it is missing, when the library set differs, when `applied > last`, or when a merge or import marker is present. `index_is_stale` (`instance.rs:456`) compares only the library set and the journal position, so it does not notice sidecars that another host's index never saw.
- The index path is hardcoded at `instance.rs:169`, `:206`, `:287` (`index_path`) and `:415` (`db/` created in recovery); `verify.rs:418–490` names `db/index.db` in its subjects. WAL is set at `fotela-index/src/lib.rs:82` (`create`) and `:113` (`open`); `open_read_only` inherits it from the file.
- The store layer is the only code that touches paths. `Stores::open_with` is `fotela-store/src/stores.rs:23`; `PlainStore` (`plain.rs`) owns `originals/`, `meta/`, `derived/` and every mutator. Staging is per library, at `originals/<slug>/.staging` (`plain.rs:17`, `:130`).
- `journal_append` opens the tail segment with `O_APPEND` (`plain.rs:707`). A journal record is one JSON line carrying its own `seq`; records are not chained to each other, only a sealed segment is chained to the next by its header.
- `serve` opens with `Instance::open` and hands it to one writer thread, which stops for good on the first journal or index error (`writer.rs:127` calls `shared.stop`). axum owns the accept loop. `watch/remove.rs:74` deletes a source file outside `submit_group`.
- New environment variables belong in `crates/fotela/src/main.rs` (`FOTELA_DATA` is `:27`, `FOTELA_DEBUG_TUNING` `:314`); `fotela-core` reads none but `FOTELA_FAILPOINT`. There is no signal handling in `crates/fotela/src`.
- design.md §11 is frozen; `LOCK`, `.fotela-lock/` and the cache are not part of it.

## Goals / Non-Goals

**Goals**

- G1. A data directory on NFS, opened by `serve` and by the CLI, behaves as one writer.
- G2. A second process that cannot lock refuses to open and says who holds the directory.
- G3. A writer that loses its claim, or whose heartbeat has not succeeded for TTL/2, stops writing and exits. This holds for a slow process. A frozen process (SIGSTOP, VM pause, a blocked `hard` mount) cannot act; writes already in the kernel may still land. The design bounds the damage and rebuilds on the next open; it does not prevent those writes.
- G4. A crash, `kill -9` included, leaves a directory the next process can take over without a person deleting files.
- G5. A local block device keeps today's locking: one exclusive `flock`, no lease records, no heartbeat. Two small things may appear: `.fotela-lock/mode`, and probe files removed before the open finishes.
- G6. The on-disk format (design §11) does not change. `.fotela-lock/` and the cache are state, never read as truth, never in the canonical dump. A snapshot of the whole directory contains them; the runbook says to delete them after a restore.

**Non-Goals**

- Two writers at once. The design narrows the window; it does not allow it.
- Object storage or FUSE-backed mounts as the data directory; they need a `BlobStore` (`openspec/changes/backup-remote-backends/`).
- Clustering, shared caches, a distributed lock service.
- SQLite on a network filesystem.
- `verify` safe beside `serve`: a separate writer-job change (D8).
- SMB/CIFS tuning and certification; NFS is the first target.

## Decisions

### D1 — One writer stays the rule

The lease is a guard, not a correctness mechanism. Every write still goes through `Writer` and `Instance::submit_group`. The lease makes a second process stop; it does not make concurrent writes safe.

### D2 — Lock modes

`FOTELA_LOCK` takes `flock`, `lease`, `none` or `auto`. The default is `auto` *(the plan said `flock`; changed by the user 2026-11-29, D11)*.

- `flock` is today's behaviour: `try_lock` on `LOCK`.
- `lease` uses the lease (D3) and also takes `LOCK` with a best-effort exclusive `flock`. `ENOLCK` and `EOPNOTSUPP`/`ENOTSUP` mean "no flock here"; every other error is fatal. This second gate stops a process that opened in `flock` mode before a switch, and it keeps a refusal on the same host at 250 ms.
- `none` skips both. It is accepted but kept out of the documentation and the CLI help until the lease has shipped and been used once; it prints a warning at every start. No `--force` flag is added.
- `auto` resolves at each open from the filesystem type: `flock` for local filesystems, `lease` for NFS and SMB/CIFS. It **refuses FUSE** (D10). It refuses an unknown network type unless `FOTELA_LOCK` names a mode (open question 5, settled: refuse).

The type comes from `statfs`. Linux: `f_type` (`NFS_SUPER_MAGIC 0x6969`, `SMB_SUPER_MAGIC 0x517B`, `CIFS_MAGIC_NUMBER 0xFF534D42`, `FUSE_SUPER_MAGIC 0x65735546`). macOS: `f_fstypename` (`nfs`, `smbfs`, `osxfuse`, `macfuse`). Other platforms (Windows included) are treated as local, silently (D11). Tests force the classification through `FOTELA_DEBUG_FSTYPE`. An explicit `flock` on a network type prints a warning that the server may ignore it.

The resolved mode is written to `.fotela-lock/mode` when that file does not exist. On a later open:

- an explicit `FOTELA_LOCK` that differs from the file is an error naming the recorded mode and the file;
- `auto` that resolves to a different mode is an error too. It never rewrites the file, because it cannot prove that no process is running in the other mode. The message says to remove `.fotela-lock/mode`, while nothing runs, to accept the change;
- a read-only open never writes the file. With no file it uses the mode it would resolve to.

### D3 — The lease: a directory of epoch records

Files under `.fotela-lock/`: `mode`, `lease.1`, `lease.2`, … A record is JSON, rewritten only by rename (never in place), so a live holder cannot produce a torn record:

```json
{"v":1,"epoch":7,"kind":"writer","seq":41,
 "owner":{"host":"nas","pid":1234,"started":"2026-11-30T09:00:00Z","command":"serve"},
 "previous":{"epoch":6,"owner":"<host:pid>"},
 "index_epoch":7,"released":false,"checksum":"<blake3 of the body>"}
```

- `kind` is `writer` or `reader` (D8).
- `owner` identifies the process for the message; it is not an identity token. *(`command` is added to the plan's record so that a refusal from another host can still say `fotela serve`, as the `write-api` requirement does.)*
- `previous` names the record this one supersedes.
- `index_epoch` is the epoch whose session last completed recovery in the owner's cache (D6). It is `null` until the writer's recovery completes; a reader copies the previous value. `null` matches nothing.
- `released` is set by a clean close, with one last `seq`.

**Freshness.** A record is stale when all of these hold:

1. at least three successful samples of the file's bytes, spread over TTL (60 s), each taking less than half a heartbeat interval (10 s);
2. the bytes (BLAKE3) are identical across all samples;
3. `released` is false (checked after the record parses; a released record needs no observation).

Each sample opens the file by path afresh, so NFS close-to-open consistency revalidates it; a descriptor is never kept between samples. *(Added to the plan; the v1 review raised it.)* A failed sample, or one slower than 10 s, restarts the whole observation, so a `hard` mount blocked by a server reboot never looks like silence. Three restarts end the open with "cannot observe the lease".

The rule needs no clock agreement: elapsed time is the local monotonic clock, and only "did the bytes change" matters. It also covers the states that must not be stuck: an empty record left between `create_new` and the first write, a record torn by a crash, a record whose checksum is permanently wrong, a record that cannot be read. All of them stay byte-identical (or unreadable) for TTL, so all of them are stale **after TTL**, never sooner.

**Acquire (writer).**

1. Create `.fotela-lock/` if needed. List `lease.*`; the highest number is `N`. A malformed name is ignored; a `lease.*` that exists but cannot be read still counts by its number.
2. If `N` exists, observe it. Fresh → refuse, naming owner, host, pid and start time. Released or stale → continue.
3. Create `lease.<N+1>` with `create_new`. If it exists (a race, or a leftover from a crash), re-list and retry from step 2; three failures end the open with an error.
4. Write the record (temp file + `fsync` + rename over `lease.<N+1>`; `fsync` the directory) with `index_epoch: null` and `previous` from record `N`.
5. Read the cache's `db/lease_epoch` (D6). If it is not equal to `previous.index_epoch`, force a rebuild. A missing or unreadable previous record (the first lease in this directory, or a stale empty one) also forces a rebuild when an index exists.
6. Run recovery, then write `db/lease_epoch = N+1`, then set the record's `index_epoch` to `N+1` on the next heartbeat.
7. Start the heartbeat and the watchdog (D4). The fence is armed.

The probe (D7) runs between steps 4 and 6, before recovery writes anything.

**Heartbeat.** Every 20 s (TTL/3), write the record with `seq + 1` to a temp file, `fsync`, rename over `lease.<epoch>`; `fsync` the directory only when the file is created. A failed write is not fatal by itself; the watchdog decides. Each heartbeat also lists `.fotela-lock/`: a higher epoch sets `lost`. *(Added to the plan:)* so does finding its own record missing or naming another owner before it renames, since that means someone removed `.fotela-lock/` while it ran.

**Watchdog.** A separate thread checks every 5 s that a heartbeat has succeeded within TTL/2 (30 s) on the monotonic clock. If not, it sets `lost`. The heartbeat thread may be blocked inside a `hard` mount; the watchdog is not.

**Release.** Stop and join the writer thread, stop the heartbeat, write `released: true` with `seq + 1`, `fsync`, then drop the `flock`. Releasing before the writer stops would let the last write land after another process has taken over. `Drop` follows the same order.

**Cleanup.** Old epochs may be deleted only below `max - 3`. The highest record is never deleted, so an epoch number is never reused. Temp files left by a crash are ignored and removed.

**Restored snapshots.** A restored directory can contain a lease whose `index_epoch` is ahead of the restored index. Step 5 catches it and rebuilds. The runbook still says to delete `.fotela-lock/` and the cache after a restore, as a safety net.

### D4 — Heartbeat and watchdog are their own threads

`DirLock` owns the lease, the two threads and the `lost` flag. They run for the life of the lock: through recovery, a long `Writer::run` closure, a rebuild, `scan` and `reextract`. They never send a job through the writer and never wait on it.

`serve` has no accept loop of its own, so a tokio task polls `lost` once a second and starts a graceful shutdown; the process exits 1 after the writer stops. The writer refuses every job once the flag is set. The watcher stops importing.

### D5 — The fence covers every truth write

`PlainStore` holds the flag and checks it at the start of every method that writes the truth:

- blobs: `stage` (`plain.rs:415`), `commit` (`:461`), `restore` (`:487`), `delete` (`:517`), `clear_staging` (`:577`);
- sidecars: `put_sidecar` (`:610`), `delete_sidecar` (`:618`);
- journal: `journal_recover` (`:654`), `journal_append` (`:693`, the most important one), `journal_seal_segment` (`:770`, it writes a new segment header);
- documents and libraries: `put_doc` (`:803`), `delete_doc` (`:811`), `create_library` (`:123`).

*(The plan listed nine; `stage`, `restore`, `journal_seal_segment` and `create_library` also write under the data root and are added here.)* The check is one atomic load. A lost lease returns `Error::LeaseLost`; the writer stops with that error. `ExternalStore` writes nothing. `derived/` is a cache and is not fenced. The table test enumerates every method of `BlobStore` and `MetaStore` and names each as fenced or read-only, so a new mutator cannot be missed silently.

`watch/remove.rs` checks the flag again immediately before `remove_file`; when it is lost, the source file is kept and reported as skipped, never as an `Err` inside `Writer::run`.

The fence narrows the window; it does not close it. A write already inside the kernel when the flag is set can still land (G3).

### D6 — The index and the cache are local, and the index records its epoch

`FOTELA_CACHE` names a local directory; the layout is `$FOTELA_CACHE/<instance_id>/db` and `.../derived`. When unset, it is the data-directory root, which is today's layout. Keying by the instance id (from `instance.json`) stops two data directories from sharing one index.

- `Env` gains `cache_root`; `Stores::open_with` takes it; `Instance::index_path` and the `db/` and `derived/` creation points resolve under it. This removes the hardcoded paths listed in Context. `verify` names the resolved path.
- The cache root must be local: its own filesystem type is checked (not whether it shares a device with the data root). A network cache is refused at open, before SQLite opens, with a message naming `FOTELA_CACHE`. A data directory on a network filesystem with `FOTELA_CACHE` unset is therefore refused the same way. A persistent local volume is required; an ephemeral container disk rebuilds the index at every start.
- SQLite stays on WAL in every case. There is no network-SQLite mode.
- `db/lease_epoch` holds the epoch of the writer whose session last completed recovery on this cache. It is written after recovery, never by a reader.
- **On acquire**, compare the previous record's `index_epoch` with `db/lease_epoch`. Different, missing, `null`, or an unreadable previous record → rebuild. Equal → trust. After recovery, write our epoch.
- `none` mode writes no lease record and leaves `db/lease_epoch` alone. It relies on the cache belonging to one machine, which the locality rule enforces.

This is what makes a takeover correct. Without it, host B can take the lease, keep its own months-old index and never rebuild: the journal is applied and the library set matches, so `index_is_stale` says nothing. A crash during recovery leaves our record's `index_epoch` `null`, so the next owner rebuilds.

### D7 — Probe the filesystem at every exclusive open

The probe lives in `fotela-store` (`Stores::probe`, `probe.rs`). It runs on an exclusive open when the data root is not classified local, or the mode is `lease`, and never on a read-only open *(the plan ran it on every exclusive open; changed by the user 2026-11-29, D11)*. It runs where imports actually commit:

- the data root;
- `meta/`;
- `originals/`;
- each existing `originals/<slug>/.staging` of a plain library. A library whose staging directory does not exist yet is skipped; it is created on first import on the same tree as `originals/<slug>/`.

An external library's folder is never touched; the probe skips it explicitly.

Checks, in order, with `fsutil::unique_name` (`fsutil.rs:22`) so a leftover from a crash cannot collide:

1. Create a file with `create_new`. Failure is fatal.
2. `fsync` it. Failure is fatal.
3. Write a second file and `rename` it over the first. Failure is fatal.
4. `fsync` the directory. `EINVAL` and `ENOTSUP` are a warning under `FOTELA_FS_CHECKS=warn` (the default) and fatal under `strict`; the warning names the check and the directory. Other errors are fatal.
5. Remove the probe files.

A small `ProbeOps` seam lets tests fail one operation. The probe cannot prove that `create_new` is atomic **across clients**, which D3 step 3 depends on. NFSv4 arbitrates an exclusive create on the server; SMB must be measured. Phase 0 records the answer for the target.

### D8 — Readers take the lease too, and that has a cost

Today `open_read_only` takes the shared lock, so `verify` and `serve` never overlap on a local disk. In lease mode a reader that took nothing would let `serve` start in the middle of `verify --full`.

The rule: in lease mode a read-only open runs D3's acquire steps 1–3 with `kind: "reader"`, writes its record with `previous.index_epoch` copied into its own `index_epoch`, and takes a shared best-effort `flock`. It runs no probe and no recovery, never writes `db/lease_epoch`, and refuses with "the index is stale; run a writable command" when `previous.index_epoch` differs from `db/lease_epoch`. It keeps its record alive with the same heartbeat and watchdog, and releases the same way, signals included. `Viewer::open` keeps the reader's lock for its life; `Viewer::beside` takes nothing, as today.

Consequences, stated plainly:

- read-only commands exclude each other on a lease filesystem; two `verify` runs cannot overlap;
- a read-only command writes one state record, and after its crash the next open waits TTL;
- a reader between two writers on the same host causes no rebuild, because it copied `index_epoch`.

Running `verify` as a writer job stays the real fix (open question 3).

### D9 — Latency, signals, and what the person sees

| Situation | Today | Lease mode |
| --- | --- | --- |
| Refuse while a writer runs, same host | 250 ms | 250 ms (the `flock` gate) |
| Refuse while a writer runs, other host, no server-side locks | 250 ms | up to one heartbeat interval (20 s) |
| Open after `kill -9` | immediate | one TTL (60 s) plus the last sample |
| Open after Ctrl-C, without the signal path | immediate | one TTL |
| Open after Ctrl-C, with the signal path | immediate | immediate |

On `SIGINT` and `SIGTERM`: stop the writer, release the lease (D3 Release), then exit. A second signal exits at once without writing `released`, so the next open waits TTL. Signals come from tokio's `signal` feature (adds `signal-hook-registry`, MIT/Apache-2.0; approved 2026-11-29, D11), installed in lease mode only, so a local disk behaves exactly as today. A synchronous command runs a small current-thread runtime on a thread of its own to wait for the signal.

While waiting, print, and refresh at each sample:

```
waiting up to 60 s to see whether nas (pid 1234, started 09:00) is still running
```

A long silence must not look like a hang.

Tests cannot wait 60 s per takeover. *(Added to the plan:)* `FOTELA_DEBUG_TUNING` gains `lease_ttl_ms`, from which the heartbeat (TTL/3), the sample limit (TTL/6), the watchdog limit (TTL/2) and its tick follow. For users the TTL stays a constant (open question 2).

### D10 — `none` stays hidden, and FUSE and object storage are out

`none` is as D2 says. `auto` on FUSE refuses: a mounted bucket is not a filesystem fotela can use (`flock` is client-local, `fsync` may not reach the object, `rename` becomes copy-and-delete). The answer is a real `BlobStore`. An explicit `flock` or `lease` on a FUSE mount is not refused: some NAS systems present their shares through FUSE (HANDOFF and design §25.5 name Unraid's), and phase 0 checks whether the target does.

### D11 — Decisions of 2026-11-29

Taken with the user when the change was approved:

- **Default `auto`.** With the plan's default `flock`, a person on NFS who sets `FOTELA_CACHE` but not `FOTELA_LOCK` would run `flock` on NFS, which is the two-writer case this change exists for. `auto` resolves to `flock` on a local disk, so nobody there sees a difference.
- **The probe runs only off a local disk** (or in lease mode). A local disk keeps today's behaviour; the only new names there are `.fotela-lock/mode` and the two index-epoch files (D12).
- **Signals: tokio's `signal` feature**, in lease mode only. tokio is already a dependency; the feature adds one crate. Built with phase B.
- **`rustix` as a direct dependency** (Unix only, `fs` feature) for `statfs`. It is in the tree already through `tempfile`, and its licences are allowed. The alternative was the first `unsafe` code in the tree.
- **Windows and other platforms classify as local, silently.** No warning at every start.
- **The rule "`serve` writes four things only" gains a fifth item**, in the user's approved wording: "lock state under `.fotela-lock/` (the mode file now; lease records once the lease exists), and the filesystem probe's own files, removed before the open finishes." When the index epoch was pulled forward (below), the parenthesis became "(the mode file and the index epoch now, with the epoch's twin `db/index_epoch` beside the index; lease records once the lease exists)".
- **Scope of the first run:** phase 0's script (the user runs it on a real NFS target from two Linux clients), phase A and phase C. Phase B waits for phase 0's answers, because D3 step 3 relies on cross-client `create_new`, which the probe cannot prove. `db/lease_epoch` (task 3.4) moves to phase B, since nothing writes it before the lease exists.
- **The index epoch is pulled forward, without the lease** (decided after the leader review). Moving `db/lease_epoch` out left a hole that the review measured: a data directory whose index had been kept in two places (a cache switched on and then off, two caches, two computers) trusted the old one, because imports write no journal record and `index_is_stale` compares only the library set and the journal position. After importing 3 photos through a cache, an open without it showed 0 and a writable open did not rebuild. The user chose to close it now (task 3.5). The cost is two small writes per exclusive open, on a local disk too.

### D12 — How the first run is built

What phases A and C leave in the tree, so that phase B starts from it:

- **Classification** is `fotela_store::fs_kind(path) -> io::Result<FsKind>` (`fskind.rs`). An `FsKind` has a `family` (`Local`, `Nfs`, `Smb`, `Fuse`, `OtherNetwork`) and a `name` for messages. `FsKind::from_name` maps a name to a kind; it serves the macOS `f_fstypename` mapping and the test override `FOTELA_DEBUG_FSTYPE=data=<name>,cache=<name>`. On macOS a type that is not known, and whose `f_flags` lacks `MNT_LOCAL`, is `OtherNetwork`.
- **Options** travel in `Env.storage: StorageOptions` (`lock: LockChoice`, `cache_root`, `fs_checks`, `fstype_data`, `fstype_cache`). `main.rs` reads the variables; `fotela-core` still reads none. Warnings go through `Env.warn`, which by default prints `warning: …` to stderr, so tests can capture them.
- **Order at open:** read `instance.json`; classify the data root and the cache; refuse a cache that is not local (so a network data directory without `FOTELA_CACHE` is refused whatever the lock mode, and the message names `FOTELA_CACHE`); resolve the lock mode and compare it with `.fotela-lock/mode`; take the lock; record the mode if none is recorded (exclusive only, after the lock is held); run the probe when D7 says so; compare the index epochs and write the new one to `.fotela-lock/` (exclusive only); open the store and the index under the cache; recover; write the epoch to `db/index_epoch`.
- **Lease mode is refused until phase B lands**, whether named or resolved by `auto`, with a message that says so and that `FOTELA_LOCK=flock` runs at the person's own risk. Nothing is recorded in that case.
- **The mode file** is `.fotela-lock/mode`: one line, `flock`, `lease` or `none`, written by `fotela_store::lock_state::record_mode` (temp file, fsync, rename). `none` is recorded too, so a later default open is refused rather than silently switching. Text that is none of the three is an error that names the file and says to remove it while nothing runs.
- **Probe files** are named `.fotela-probe-<unique>`. The probe first removes leftovers of that name in each directory, and `PlainStore::libraries` skips hidden entries of `meta/`, so a leftover from a crash cannot stop an open.
- **The index epoch** (task 3.5): every exclusive open draws a new epoch (a random ULID, not from `Env.ids`, so the deterministic ids of tests do not move) and writes it to `.fotela-lock/index_epoch` before recovery and to `db/index_epoch` beside the index (`<cache_dir>/db/`) after recovery succeeds, both one line through `fotela_store::lock_state::record_epoch`. At open the two are compared first: different, or only one present, forces a rebuild; both absent (a directory from before epochs, or one never opened for writing) counts as equal, so nothing rebuilds on upgrade. An open that stops between the writes leaves them different, and the next open rebuilds; writing the index side first would let a crash during a rebuild leave an old index that looks current. A read-only open only compares: it warns through `Env.warn`, `Viewer::open` refuses, and `verify` reports an `index-stale` warning and skips its count and rebuild comparisons. In phase B, lease mode replaces the data side with the previous lease record's `index_epoch`, and the value becomes the lease epoch (task 3.4).
- **The cache:** `Stores::open_in(root, cache_dir, durability)` puts `derived/` under `cache_dir`; `Stores::open_with(root, durability)` stays, as `open_in(root, root, durability)`. `Instance` keeps `cache_dir` (the data root, or `<FOTELA_CACHE>/<instance_id>`) and builds the index path from it. `verify` names `db/index.db` as today when no cache is set, and the full index path when one is.

### D13 — How phase B is built (2026-11-30)

Built after phase 0 measured Unraid's NFS 4.1 (design §29.5: `create_new` atomic across clients, so D3 step 3 stands). Design §29.9 describes it in full. Where it departs from D3–D9:

- **The fence has two states.** Lost (final, as D5 says) and *stopping*, which the first signal sets: the store refuses every write, so the release comes after the last one, and a lost lease is never released.
- **The index-epoch pair stays in lease mode.** D12 said the lease's `index_epoch` would replace the data side; both are compared, and either one asking for a rebuild rebuilds. Kept so that a directory switched back to `flock` never trusts a stale index.
- **A reader refuses a directory with no lease record yet** (no previous `index_epoch` matches nothing).
- **The release does not join the heartbeat thread**, which may be stuck in a `hard` mount; it waits at most half the lifetime for the record. `serve` and `watch run` wait at most 5 s for the writer after a loss, then exit 1 anyway.
- **`serve` and `watch run` stop their writer on a thread of their own** on the first signal, so a second signal is still heard.
- **A watched file kept by the fence is reported as failed**, not skipped, so that the next start tries it again.
- **Test switches**: `lease_ttl_ms` in `FOTELA_DEBUG_TUNING`, `flock=none` in `FOTELA_DEBUG_FSTYPE` (no `flock`, as another computer sees it), and `FOTELA_FAILPOINT=<point>:pause=<ms>`.

## Risks / Trade-offs

- **A false takeover during an outage.** The observation restarts on any stalled sample, and the holder fences itself after TTL/2 without a successful heartbeat, so the old writer stops before the new one believes it is alone. Writes already blocked in the kernel can still land after the takeover. The next writer rebuilds the index; `verify` reports the journal break.
- **Two writers in the window.** Not "one duplicate record". `journal_append` uses `O_APPEND`, which NFS does not make atomic across clients: records can interleave, and a torn record can sit in the middle of a segment. Even complete records break the journal: each carries its own `seq`, so a stale writer's record at the wrong position makes the rebuild stop with `Damaged` ("journal record at position X says it is number Y", `rebuild.rs:112`) and `verify` report `journal-gap` (`verify.rs:358`). Recovery truncates only a torn tail, so a mid-segment break means restoring that segment from a backup or losing the decisions after it. The lost-lease message says this, not only this document.
- **NFS attribute caching.** `actimeo=1` keeps lease reads from being served out of the attribute cache for longer than the heartbeat interval; without it two samples can see the same cached bytes and call a live writer stale. A fresh `open` per sample adds close-to-open revalidation.
- **`soft` mounts.** A `soft` mount can fail a write with `EIO` mid-import and stop the writer for good. `hard` is required; it blocks during an outage, and the watchdog turns that into a lost lease rather than a second writer.
- **NFS server reboot.** The lease file survives, but the holder's heartbeat does not; the holder exits and the next open waits TTL.
- **A frozen process** (SIGSTOP, VM pause) cannot run the watchdog. The takeover still happens after TTL; the frozen process's blocked writes may land afterwards.
- **A backup tool that snapshots the root** captures the lease and the cache. The runbook says to delete `.fotela-lock/` and the cache after a restore; the index-epoch check makes that a safety net.
- **Read-only commands serialize on NFS** → accepted; open question 3.
- **Performance.** One heartbeat write and one directory listing every 20 s; negligible beside an import. A read-only command on NFS pays the same.
- **Local cache loss** → the index rebuilds; the truth is untouched.

## Deployment recipe (NFS)

```
# /etc/fstab on the machine that runs fotela
nas:/volume1/photos  /srv/fotela-data  nfs  hard,vers=4.1,actimeo=1,noatime  0 0

export FOTELA_DATA=/srv/fotela-data
export FOTELA_CACHE=/var/lib/fotela-cache      # persistent local disk, same machine
export FOTELA_LOCK=auto

target/release/fotela serve --listen 127.0.0.1:8470 --origin https://photos.example \
  --trust-proxy 127.0.0.1
```

## Migration Plan

- Existing directories: the first exclusive open writes `.fotela-lock/mode = flock`; no lease records, no rebuild, no layout change. Default behaviour is unchanged on a local disk.
- A data directory on a network share (an `smbfs` mount on macOS, an NFS mount on Linux) that works today without `FOTELA_CACHE` is refused after this change until `FOTELA_CACHE` names a local folder. The message says so. This is intended: SQLite with WAL must not live there.
- To move a data directory to NFS: stop fotela, copy the truth without `.fotela-lock/` and without `db/` and `derived/`, set `FOTELA_CACHE` to a persistent local folder and `FOTELA_LOCK=lease` (or `auto`), mount as in the recipe, then open once. The index rebuilds on the new host.
- To change the mode of a directory in place: stop every process that uses it, remove `.fotela-lock/mode`, open with the new mode.
- Rollback to a local disk: stop every process, copy the truth back, delete `.fotela-lock/`, open with `flock`. Deleting `.fotela-lock/` while a holder runs is unsafe (epoch numbers restart); the holder's heartbeat notices its record gone and stops (D3), but the window is one heartbeat.

## Open Questions

1. ~~New dependency for signals.~~ Settled 2026-11-29: tokio's `signal` feature (D11).
2. `TTL = 60 s`, heartbeat 20 s, watchdog 30 s. A slow NFS server may need 90 s. A constant for users, not a tuning variable, unless a real deployment needs it (tests use `lease_ttl_ms`).
3. Is the reader-lease cost acceptable, or should the next change make `verify` a writer job and drop the reader lease?
4. SMB: does the server arbitrate `create_new` across clients, and does the client honour `fsync` on a rename? Measure before the SMB phase.
5. ~~Unknown network type under `auto`.~~ Settled: refuse unless `FOTELA_LOCK` names a mode.
6. Should the heartbeat use the server's clock (`stat` of a fresh file) to refuse faster than one heartbeat interval across hosts? Measure in phase 0; not designed in.
7. Cache pruning: old `<instance_id>` folders are never removed; a `fotela cache prune` can come later.
