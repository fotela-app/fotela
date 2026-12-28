---
title: Opening a data directory, and file systems without reliable locks
status: current
last_reviewed: 2026-12-04
applies_to: [crates/fotela-core/src/dirlock.rs, crates/fotela-core/src/lease.rs, crates/fotela-store/src/fence.rs, crates/fotela-store/src/probe.rs, scripts/test-nfs.sh]
---

# Opening a data directory, and file systems without reliable locks

`Instance::open` takes the exclusive lock and runs recovery (clear staging, truncate a torn journal tail, finish an interrupted merge named by `meta/<slug>/.merging` and then rebuild, reconcile an interrupted import, replay unapplied records, or rebuild). `Instance::open_read_only` takes the shared lock and repairs nothing (`verify`, `status`); in lease mode it does write one thing, its own reader record under `.fotela-lock/`. `Viewer` (`fotela-core/src/view.rs`) is the read side: `Viewer::open` takes the shared lock and refuses to open if the index is behind the truth files; `Viewer::beside(&Instance)` takes no lock and is what `serve` uses next to its own writer.

Before the lock, `place()` (`instance.rs`) classifies the data root through `fotela_store::fs_kind` (rustix `statfs`; Windows is always local) and puts `db/` and `derived/` in the cache folder (`Env.storage.cache_root`, from `FOTELA_CACHE`, as `<cache>/<instance_id>/`; the data root when unset); a cache that is not on a local disk is refused before any database opens. `DirLock` (`fotela-core/src/dirlock.rs`) then resolves the lock mode, compares it with `.fotela-lock/mode` (written once, by the first exclusive open, never rewritten), and takes the `flock` on `LOCK` (in flock mode). In lease mode (design §29.9, `fotela-core/src/lease.rs`) it takes a best-effort `flock` as a second gate (no locks on the file system is fine; held is "in use", naming the holder from its record) and then the lease: `.fotela-lock/lease.<epoch>` records, a holder judged gone only when its record is released or stayed byte-identical for a whole lifetime (60 s; `lease_ttl_ms` in `FOTELA_DEBUG_TUNING` for tests), the next epoch taken with `create_new`, then a heartbeat thread (every third of the lifetime) and a separate watchdog. Once a higher epoch appears, its record is gone, or no heartbeat succeeded for half the lifetime, the lease is lost and the fence closes: `PlainStore` checks `Fence` (`fotela-store/src/fence.rs`) first in every method that writes the truth and refuses with `StoreError::Fenced`; the writer thread runs no job after that; `serve` and `watch run` exit 1 and never fall back to `flock`. A signal (installed only in lease mode, through `Env.on_lease`; `crates/fotela/src/signals.rs`) sets the fence to "stopping" and has the writer drop the instance, which writes `released` after the last write; a second signal exits at once without releasing. A lost lease is never released, and the release never waits for the heartbeat thread (it may be stuck in a `hard` mount). After recovery a lease-mode writer writes its epoch to `db/lease_epoch` and into its record's `index_epoch`; the next writer rebuilds when the previous record's `index_epoch` differs from its cache's `db/lease_epoch` (the index-epoch pair below is compared as well), and a reader refuses. `FOTELA_DEBUG_FSTYPE=…,flock=none` turns the `flock` gate off in tests, so that only the lease keeps processes apart. Off a local disk an exclusive open runs the probe (`fotela-store/src/probe.rs`) before recovery. Every exclusive open then draws a new index epoch (a random ULID, not from `Env.ids`), writes it to `.fotela-lock/index_epoch` before recovery and to `db/index_epoch` beside the index after recovery succeeds; when the two differ at open (another cache or computer wrote since, or the last open stopped partway; both absent counts as equal) the index is rebuilt, and a read-only open warns, `Viewer::open` refuses and `verify` reports `index-stale` (`epoch_differs` in `instance.rs`, design §29.3). Keep that order: writing the index side first lets a crash during a rebuild leave an old index that looks current. `fotela-core` reads no environment variable for any of this: `main.rs` fills `Env.storage`, and warnings go through `Env.warn`.

`serve` opens with `Instance::open` (so it runs recovery at start, and says what it did) and hands the `Instance` to one writer thread (`fotela-core/src/writer.rs`); read requests use the viewer's own read-only connection. So while `serve` runs, every other command, `verify` and `status` included, exits with "in use"; the message says a running `fotela serve` holds the directory. "In use" is said only after the lock has stayed taken for 250 ms: a lock just released can look held for a moment, most likely because a child process another thread is starting (a decoder) briefly holds a copy of every descriptor; not proven (this made `tests/view.rs` fail most runs until 2026-11-25).

## 29. File systems where file locks cannot be trusted

OpenSpec change `lockless-filesystems` (archived on the maintainer's machine, not published), plan `docs/plans/2026-11-29-lockless-filesystems.md` (v3, not published). The goal is that one data directory can live on more than one kind of file system: a local disk, a network share, and later others. NFS comes first (v3/v4, Linux clients), SMB/CIFS second. FUSE and object storage are out of scope (they need a new `BlobStore`, not a kind of lock).

On a local disk the `flock` on `LOCK` keeps a second writer out. On a network file system it cannot be trusted: when NFS has no `lockd`, when v3 is mounted with `nolock`, or when a reconnect loses the lock, a second process does not get a clean error. It becomes a second writer: two processes append to the same journal segment (on NFS `O_APPEND` is not atomic across clients), import into the same staging folder, and change the same sidecar. The index cannot live there either: SQLite in WAL mode cannot be on a network file system.

So off a local disk fotela keeps the index and thumbnails in a cache on a local disk (§29.3), checks the file system at open (§29.4), and keeps other processes out with a lease (§29.9). With the default settings (`FOTELA_LOCK=auto`, plus `FOTELA_CACHE`) a data directory on NFS or SMB opens in lease mode.

It was built in two rounds. On 2026-11-29: the measuring script of phase 0, phase A (lock modes) and phase C (the cache, the probe). On 2026-11-30: the lease (phase B), only after phase 0 had measured a real NFS (§29.5), because the lease's takeover step relies on `create_new` being atomic across clients, and the probe cannot prove that.

Four places, decided by the user, differ from the plan: the default mode is `auto` (the plan said `flock`); the probe runs only off a local disk or in lease mode (the plan said on every exclusive open); signals use tokio's `signal` feature (the plan said `ctrlc`); `rustix` is a direct dependency (`statfs` needs it; it was already in the dependency tree through `tempfile`, and its licence was already on the allow-list).

### 29.1 Which file system it is

`fotela_store::fs_kind(path)` (`fskind.rs`) returns `FsKind { family, name }` (`FsKind::is_memory` tells `tmpfs` and `ramfs`, for [the encrypted mode](encrypted-mode.md)). `family` is one of: local, NFS, SMB, FUSE, other network file system:

- Linux: `f_type` from `statfs`, its low 32 bits looked up in a table (NFS `0x6969`; SMB `0x517B`, CIFS `0xFF534D42`, SMB2 `0xFE534D42`; FUSE `0x65735546`; AFS, Ceph, 9p, Coda, NCP, OCFS2, GFS2 and Lustre count as other network file systems; everything else counts as local, with names such as ext4 and xfs, and an unknown one is written in hex).
- macOS: `f_fstypename` from `statfs` (`nfs`, `smbfs`, `osxfuse`/`macfuse`, `afpfs`/`webdav`…); an unknown name without the `MNT_LOCAL` flag counts as another network file system.
- Windows and other platforms: always local, with no warning.

Tests make the data directory or the cache count as one kind through `FOTELA_DEBUG_FSTYPE=data=<name>,cache=<name>` (the names are read with the macOS table, plus Linux FUSE subtypes such as `fuse.shfs`).

### 29.2 Lock modes

`FOTELA_LOCK` is `auto` (the default), `flock`, `lease` or `none` (`dirlock.rs`):

| The data directory is on | `auto` gives |
|---|---|
| A local disk | `flock` |
| NFS, SMB/CIFS | `lease` (§29.9) |
| FUSE | Refused (nobody can say what it does to locks, renames and flushes; on Unraid a rename was measured not to be atomic, §29.5); set `FOTELA_LOCK=flock` to try it |
| An unknown network file system | Refused; it asks you to choose one with `FOTELA_LOCK` |

- `FOTELA_LOCK=flock` set explicitly off a local disk: it opens, with one warning on every open (`warning: … a flock there may not keep a second fotela process out`).
- `FOTELA_LOCK=none`: no lock at all, with one warning on every open ("nothing stops a second fotela process from writing to … at the same time"). It is recorded as `none` like any other mode.
- **The recorded mode**: the first exclusive open (after it has the lock) writes the mode into `.fotela-lock/mode`, one line, for example `flock`. After that: when an explicitly requested mode differs from the recorded one, the open is refused, naming the recorded mode and that file. When the mode `auto` works out differs from the recorded one (for example, the folder is now mounted another way), the open is refused too, and **the file is not changed** (it cannot prove that no process is running in the other mode); the message says to set `FOTELA_LOCK` to the recorded mode, or to "remove that file while nothing runs to accept the change". A read-only open never writes this file. Any other text in the file is refused too.
- On a local disk with nothing set: the `flock` on `LOCK`, the 250 ms, the "in use" message. Besides `LOCK`, the only lock-state files are `.fotela-lock/mode` and the two index-epoch files (§29.3).

### 29.3 The index and thumbnails on a local disk

`FOTELA_CACHE` names a folder on a local disk. `db/` and `derived/` go under `<FOTELA_CACHE>/<instance_id>/` (separated by instance id, so two data directories that share one cache do not mix). When it is not set, the cache is the data directory itself.

- An open first checks whether the place of the cache (the data directory when it is not set) is a local disk. If not, it refuses before it opens any database, and the message names `FOTELA_CACHE`. So **a data directory on NFS or FUSE is always refused without `FOTELA_CACHE`**, whatever the lock mode. A cache that is itself on a network file system is refused too.
- So a data directory on a network share (for example `smbfs` mounted on macOS) needs `FOTELA_CACHE` to open. This is intended.
- The cache must be on a local disk that is not cleared; a temporary disk in a container means the index is rebuilt at every start.
- When `verify` mentions the index, it still writes `db/index.db` when no cache is set, and the full path when one is.
- **The index epoch.** The reason is a consequence that was measured: when one data directory has used indexes in two places (first without `FOTELA_CACHE` and later with it, or the other way round; two caches; two machines, each with its own cache), going back to the old index treats it as current. An import writes no journal, and `index_is_stale` compares only the set of libraries and the journal position, so it cannot see this: after importing 3 pictures with the cache and looking again without it, `status` says 0, and opening once with a writing command does not fix it either. How it works:
  - Every exclusive open (after the lock and the probe) draws a new epoch (a random ULID, not through `Env.ids`, so the fixed ids in tests are not affected). It writes it into the data directory's `.fotela-lock/index_epoch` **before recovery**, and into `db/index_epoch` beside the index **after recovery succeeds** (in the cache, or in the data directory's `db/` when no cache is set). Both are one line, written through a temporary file, a flush and a rename.
  - When the two differ at open, the index is rebuilt, and the log says "rebuilding the index: it is not the index the last writer of this data directory kept up to date (…)". One present and the other absent also counts as different (for example after `.fotela-lock/` was deleted, or with a new cache). **Both absent counts as equal**: a data directory from before the index epoch existed, and one not yet opened exclusively since `init`, are not rebuilt because of this.
  - When recovery stops partway (an error, or the process is killed), the data-directory side is already new and the index side is still old, so the next open rebuilds. Writing the index side first would not work: dying during a rebuild would leave both sides equal while the index is old. The test `an_open_whose_recovery_fails_leaves_the_index_untrusted` fails when the two steps are swapped.
  - A read-only open only compares and never writes. When they differ, each read-only command warns once ("the index in … is stale"), `Viewer::open` refuses, and `verify` reports an `index-stale` warning (the kind the next start fixes, like `index-behind`); it then neither compares entry counts nor compares against a rebuild.
  - The cost: on a local disk too, every exclusive open writes two more small files (one `fsync` each, plus the folder's `fsync`). `serve` writes them at start as well; they are part of the lock state under `.fotela-lock/`, the fifth of the things `serve` writes (the list is in `CLAUDE.md`, "Rules specific to this project").
  - In lease mode a second pair is compared as well: the previous lease record's `index_epoch` against `db/lease_epoch` (§29.9). Either pair can make the open rebuild.

### 29.4 Checking the file system (the probe)

When the data directory is not on a local disk (or in lease mode), every exclusive open, after it has the lock and before recovery, does this once in each of the data directory, `meta/`, `originals/` and every existing `originals/<slug>/.staging` of an ordinary library: create a file (`create_new`), flush it, create a second file and rename it over the first, flush the folder, then delete the file. An external library's folder is never touched. A read-only open never probes. On a local disk nothing is done.

- The probe's files are called `.fotela-probe-<…>`. Each time, it first deletes files of the same name left by an earlier crash, and entries under `meta/` that are hidden or are not folders are not taken as libraries, so a leftover file cannot block an open.
- A folder flush that is refused with a "not supported" error (`EINVAL`, `ENOTSUP`, `EOPNOTSUPP`): with `FOTELA_FS_CHECKS=warn` (the default), one warning that names the folder; with `strict`, the open is refused. Any other failure refuses the open, naming which step and which folder.
- An open that probed leaves one log line: "checked how the file system behaves (create, flush, rename, flush a folder)".
- The probe cannot prove that `create_new` is atomic across clients; phase 0 measures that (§29.5).

### 29.5 Phase 0: measuring on a real NFS

`scripts/probe-nfs-target.sh <dir-on-the-mount> a|b [--rounds N]` runs at the same time on two Linux machines that mount the same export, one as `a` and one as `b` (started within two minutes of each other), and writes only in `<dir>/fotela-probe/`. It measures: whether an exclusive `flock` held by one machine can be taken by the other; whether `O_CREAT|O_EXCL` is atomic across clients (both sides race for the same set of file names, and it counts as atomic only when exactly one side wins each round; one side winning every round means there was no real race, and counts as "inconclusive". Each round has its own start time, 50 ms apart, and each side adds its own random delay of 0–20 ms, so which side reaches the server first changes from round to round; with only a common start, the machine with the faster round trip leads from the first round and wins every round after it, see the first run below. The number of rounds that started late is reported); when a file is renamed over another, whether the other machine, reopening it for every read, ever fails to read it or reads half of it; what `fsync` of a file and of a folder returns; whether the mount is FUSE. `a` prints and saves `summary.txt`. Exit codes: 0 everything was measured and is safe, 1 something measured is unsafe, 3 something is inconclusive or failed, 2 usage, a missing tool, or the other machine did not come. What cannot be measured never counts as a pass.

At first it ran only in one Debian container, with both roles sharing a local folder (overlay, not NFS): `flock` refused, `create_new` atomic (of 2000 rounds a won 997, b won 1003), rename atomic, both kinds of `fsync` fine, exit code 0.

**2026-11-29: measured on Unraid's NFS (the user agreed).** What was measured is "an Unraid user share over NFS 4.1", not NFS in general:

- Server: Unraid 7.4.1 (kernel 6.18.64), one user share (on the cache pool only; the pool is btrfs), with an NFS export opened for this test (`async`, like the other shares). On the server, `shfs` (FUSE) serves `/mnt/user/<share>`; the clients see a plain `nfs4`, and "FUSE: no" is about the client only.
- Client `a`: a Proxmox host (kernel 7.0.14-26-pve, Debian 13.8), over the LAN (whether it was wired was not checked), on a new temporary mount point, `hard,vers=4.1,actimeo=1`, checked with `findmnt` after mounting. Median of one `create_new`: 2.0 ms.
- Client `b`: a throwaway OrbStack virtual machine on this Mac (Debian 13, kernel 7.2.12-orbstack), with the same mount options. It cannot reach the LAN (probably because macOS did not give OrbStack the "Local Network" permission), so it reached Unraid through Tailscale. Median of one `create_new`: 13.8 ms. Both sides use NTP; the clock difference is within an ssh round trip (0.04–0.07 s).

First run (the original script): `create_new` inconclusive; a won all 2000 of 2000 rounds. The cause was not the clock difference (b reported no late starts) but the different speeds: both sides raced in the same order, and the faster machine led from the first round on. So the script was changed as described above, with a start time per round and a random delay on each side. Everything else was the same as in the second run.

Second run (the changed script), exit code 0:

```
mount:       nfs4 (FUSE: no) options: vers=4.1,hard
flock:       refused
create_new:  atomic (a won 1826, b won 174, neither won 0 of 2000 rounds; rounds started late: a 0, b 1)
rename:      atomic as seen from the other client (reads: gaps 0, torn 0, good 10000, failed 0 [-], new value seen 9993)
fsync file:  a: ok  b: ok
fsync dir:   a: ok  b: ok
```

What this shows, and what it does not:

- `create_new`: one run, and no round won by both sides. Inferred from the ratio of wins (each side delayed at random by 0–20 ms, b won 174 rounds), b's requests reached the server on average about 12 ms after a's (delay plus clock difference; inferred, not measured). By that inference, about 40 rounds reached the server less than 0.5 ms apart, and about 80 less than 1 ms apart. So the conclusion is "one run, a few dozen truly close races, and none won by both sides", and D3's takeover step, which relies on this, needs no redesign on this target for now. Timing by round works only while that mean difference is smaller than the 20 ms random delay; with a larger difference a wins every round again and the script reports "inconclusive".
- `flock` is mutually exclusive between the two machines (NFSv4 treats it as a byte-range lock on the whole file). This is still no reason to trust `flock`: what happens to the lock after a server restart or after a client's lease expires was not measured this time.
- Rename over a file: the other machine reopened it to read 10000 times, and not once failed to read it or read half of it.
- Every `fsync` returned success, but the export is `async` (every export on Unraid is): the server answers that a commit succeeded before the data is on disk. So when the **server** crashes or loses power, the client's `fsync` guarantees nothing, and fotela's write order does not hold on this share. A killed fotela process or client is not affected. To put a library there, the export should be `sync`; how to set that on Unraid was not checked. The script cannot measure this; it was seen in `/etc/exports`.
- Synology has NFS too; it was not measured.

**2026-12-26: measured on Unraid's own user shares, on the server itself (the user agreed).** Unraid 7.4.1, from containers
running as 99:100, on a new share whose files all lay on the pool:

| | `/mnt/user/<share>` (`shfs`, FUSE) | `/mnt/cache/<share>` (the pool, btrfs) |
|---|---|---|
| A file replaced by rename for 12 s while three processes open it by its path | "No such file" in 1,191 of 81,623 opens (4,189 renames) | never, in 3.5 million (6,509 renames) |
| `create_new` raced by 8 processes, 150 rounds | one winner each | one winner each |
| `flock` against a second container, and after `kill -9` of the first | refused, then free | refused, then free |
| `fsync` of a folder | ok | ok |

A lock on the same file, taken through `/mnt/cache` and tried through `/mnt/user`, was granted a second time (tried once). So on
`shfs` a document fotela is replacing can be missing for a moment, and one data directory has two paths that do not know of each
other. FUSE stays refused. Not measured: a share across several disks, the mover, a power cut.

### 29.6 Deployment

```sh
# /etc/fstab on the machine that runs fotela
nas:/export/photos  /srv/fotela-data  nfs  hard,vers=4.1,actimeo=1,noatime  0 0

export FOTELA_DATA=/srv/fotela-data
export FOTELA_CACHE=/var/lib/fotela-cache   # a local disk on the same machine that survives a restart
fotela init /srv/fotela-data                # the first time; init needs FOTELA_CACHE too and refuses without it
fotela serve
```

`FOTELA_LOCK` need not be set: on NFS `auto` is the lease (§29.9). Mount with `hard` (`soft` can give `EIO` in the middle of an import, and the writer thread then stops; `hard` hangs while the server is away, and the watchdog turns that into "lease lost" rather than a second writer). `actimeo=1` keeps the side that observes the lease from reading an old record from the attribute cache. The server's export must be `sync`; otherwise `fsync` counts for nothing when the server loses power (§29.5).

A data directory on NFS that was opened with `FOTELA_LOCK=flock` set explicitly (the only way before the lease was built) has `flock` recorded; to switch to the lease, stop every process and delete `.fotela-lock/mode`.

To change the mode: stop every process that uses this directory, delete `.fotela-lock/mode`, and open with the new mode. After a data directory is put back from a copy, delete `.fotela-lock/` and the cache. (A backup does not hold `.fotela-lock/`, so `fotela backup restore` makes a new data directory without it.)

### 29.7 Verification

The tests of lock modes, the cache, the probe and the index epoch are in `fotela-store` (`fskind.rs`, `lock_state.rs`, `tests/probe.rs`), `fotela-core` (`tests/cache.rs`, `tests/lock_modes.rs`, `tests/index_epoch.rs`) and `fotela` (`tests/locking.rs`, against the real executable). The lease's tests are listed in §29.9.

Measured on 2026-11-29 (macOS arm64):

- With the comparison in `index_epoch.rs` changed to always "equal", 6 of its 10 tests failed; with the order of the two epoch writes swapped, the recovery-failure test failed.
- The long `equivalence` run passed (release build): 1014 s before the index epoch was added, and 1065 s in another run after. The open and recovery paths changed, and "live index equals rebuilt index" still holds.
- With nothing set, behaviour on a local disk did not change: `fixtures/plain-v1/` still reads, and the "in use" message is word for word the same.
- The commands of §29.6, as they were then, were run once against a temporary folder: a local disk records `flock`; `FOTELA_CACHE` puts `db/` and `derived/` under `<cache>/<instance_id>/`; posing as NFS without a cache is refused, naming `FOTELA_CACHE`; with `flock` set explicitly, a warning, the probe, and it works; a misspelt `FOTELA_LOCK` gives exit code 2. (At that time `auto` with a cache was still refused off a local disk; it now gives the lease, and §29.9 records the run of the commands since.)
- Linux (an OrbStack Debian container, arm64, run as root): one test fails there, `a_server_that_cannot_write_the_journal_answers_with_an_error_and_stops` in `crash.rs`. It makes a journal segment read-only, but root is not limited by permissions, so the write succeeds all the same. The same test program passes in the same container as an ordinary user (`setpriv --reuid=65534`). Run the whole suite in a container as an ordinary user, or remember this one.

### 29.8 Not built, not verified

- For what the lease does not do and what was not measured, see the end of §29.9.
- The index epoch cannot protect against a fotela from before it existed: such a version neither reads nor writes the epoch and uses only the index in the data directory. When an old version opens the directory after `FOTELA_CACHE` was used, it still takes the old index in the data directory as current. The other way round (an old version wrote, then a newer version opens) is fine: the old version changed exactly the index in the data directory, and neither epoch changed.
- Phase 0 was measured only once, on one target (2026-11-29, an Unraid user share over NFS 4.1, §29.5): Synology, other NFS servers and NFS 3 were not measured; what locks and leases do on a server restart was not measured (a network cut was, in the acceptance run of §29.9); the export is `async`, so `fsync` counts for nothing when the server loses power.
- fotela has run on NFS only in the loopback test (`scripts/test-nfs.sh`) and the acceptance run on one real target (both §29.9). CI does not run on NFS: there the NFS tests print `NOT TESTED`.
- SMB/CIFS: only the type is recognised; its behaviour has not been tested.
- On Windows everything counts as a local disk; a network drive is not recognised either.
- On Linux the `statfs` branch has recognised NFS by itself in the loopback test (an arm64 virtual machine) and on the x86_64 host of the acceptance run. Locally, other Linux file systems were seen only in an arm64 container (overlay is recognised as local); CI runs Linux x86_64 on a local disk.

### 29.9 The lease (phase B)

Built on 2026-11-30, after phase 0 had measured Unraid's NFS (§29.5: `create_new` is atomic across clients, so the takeover step needs no redesign). It follows D3–D9 of the OpenSpec `design.md`; where it differs is at the end of this section. Code: `fotela-core/src/lease.rs` (the record, observing, taking the lease, heartbeat, watchdog, release), `fotela-store/src/fence.rs` (the fence), `fotela-store/src/lock_state.rs` (reading and writing lease files), `fotela-core/src/dirlock.rs` (how lease mode takes the lock), `crates/fotela/src/signals.rs` (signals). It did not change the on-disk format or `SCHEMA_VERSION`.

**The record.** `.fotela-lock/lease.<epoch>`, one JSON document, for example

```json
{"v":1,"epoch":7,"kind":"writer","seq":41,"owner":{"host":"nas","pid":1234,"started":"2026-11-30T09:00:00Z","command":"serve"},"previous":{"epoch":6,"owner":"nas:1200"},"index_epoch":7,"released":false,"checksum":"<BLAKE3 of the fields before it>"}
```

It is rewritten only through "temporary file, flush, rename over", so a read sees either the old record or the new one. `kind` is `writer` or `reader`. `owner` is used only to say who it is in messages. `index_epoch` is the epoch of the index this writer uses after recovery; it is `null` before recovery is done, and a reader copies the previous record's. `released` is written by a normal exit. A record with a wrong checksum, an empty one or a half-written one is always taken as "unreadable".

**How a holder is judged gone.** No clocks are compared; only whether the bytes changed. Each read reopens the newest record by its path (NFS close-to-open revalidates it), about once every 1/60 of a lifetime. When `released` is true, the lease is taken over at once. The holder is gone only when at least three reads, spanning a whole lifetime (60 s), all saw the same bytes. When the bytes changed, someone holds it: the open is refused, naming the host, process id, start time and command. When one read fails or takes longer than 1/6 of the lifetime (10 s), observing starts again from the beginning; when that happens three times, it ends with "cannot observe the lease", so a `hard` mount that hangs while the server restarts is never taken as "gone". An empty, half-written or unreadable record also counts as gone only after a full lifetime of watching, never sooner. While waiting, about every 10 s it says "waiting up to N s to see whether `fotela serve` on nas (process 1234, started …) is still running".

**Taking the lease.** List `lease.*` (badly named files do not count; unreadable ones still count by their number); the largest is N. Observe N (the paragraph above). If someone holds it, refuse. If nobody does, create `lease.<N+1>` with `create_new`; if it already exists (someone else got there first), go back and observe it; after three lost races, report an error. Write the record (a writer's `index_epoch` is `null`). Delete old records 3 or more below N+1 (the largest is never deleted, so an epoch number is never reused), and delete temporary files left by other processes. Start two threads, the heartbeat and the watchdog. Only after that come the probe and recovery.

**Heartbeat and watchdog.** The heartbeat runs every 1/3 of a lifetime (20 s). First it lists the folder: an epoch higher than its own means the lease is lost. Then it reads its own record: a record that is gone, or that is not the bytes it last wrote (someone deleted `.fotela-lock/`), also means lost. Then it rewrites the record with `seq` plus one. A failed write is not in itself a loss; the watchdog decides. It looks every 1/12 of a lifetime (5 s), and when no heartbeat has succeeded for more than half a lifetime (30 s), the lease is lost. The heartbeat can hang in a `hard` mount; the watchdog cannot.

**The fence.** `PlainStore` holds a shared flag and checks it at the start of every method that writes the truth (`stage`, `commit`, `restore`, `delete`, `clear_staging`, `put_sidecar`, `delete_sidecar`, `journal_recover`, `journal_append`, `journal_seal_segment`, `put_doc`, `delete_doc`, `create_library`); when it is closed, the method returns `StoreError::Fenced`. The table test `a_lost_lease_refuses_every_truth_writing_method_and_changes_nothing` lists every method of the two traits as "fenced" or "read-only", so a writing method added later cannot be missed. The fence closes in two ways: **lease lost** (final; it means another process may have taken over, and the message says that writes already on their way may have damaged the journal and that `fotela verify` can show where); and **stopping on a signal** (below). After the fence closes, the writer thread runs no job. A watched folder checks the fence again before it deletes a source file, and leaves the file when the fence is closed (counted as failed in the report, tried again at the next start). A write already handed to the kernel cannot be stopped (G3).

**The index follows the lease.** After recovery the writer writes `db/lease_epoch` (in the cache, beside the index) = its own epoch, and sets the record's `index_epoch` to it. When the next writer opens, it compares the previous record's `index_epoch` with `db/lease_epoch` in its own cache. When they differ, when one is missing, when it is `null`, or when the previous record is unreadable, the index is rebuilt. The index-epoch pair of files from §29.3 is still written and still compared; when either of the two says rebuild, the index is rebuilt (OpenSpec D12 says the lease one replaces it; it is kept so that after a switch back to `flock` mode the wrong index is still never trusted).

**Readers take the lease too.** A read-only open (`verify`, `status`, `Viewer::open`) takes a lease with `kind: "reader"`, copies the previous record's `index_epoch`, and does not probe, recover or write `db/lease_epoch`. When the previous record's `index_epoch` differs from `db/lease_epoch` in the cache, it refuses and asks you to run a writing command first (a directory with no lease record yet also counts as different). The cost, as D8 says: in lease mode two read-only commands cannot run at the same time, and after a reader crashes the next open waits one lifetime. `Viewer::beside` takes nothing, as before.

**`flock` is a second gate.** In lease mode a best-effort `flock` is also taken on `LOCK` (exclusive for a writer, shared for a reader). A file system without locks (`ENOLCK`, `EOPNOTSUPP`/`ENOTSUP`) is not an error. When the `flock` is held, the open is refused after 250 ms, naming the holder from the newest record. So on the same machine (and on a server that honours `flock` across clients, like the Unraid in §29.5) a second process is refused at once, without waiting for a heartbeat. Tests turn this gate off with `FOTELA_DEBUG_FSTYPE=…,flock=none` and rely on the lease alone.

**Signals.** They are installed only when a lease is taken (`Env.on_lease` tells the command line); on a local disk everything is as before. The first SIGINT or SIGTERM closes the fence ("stopping"). `serve` and `watch run` stop the writer thread (on another thread, so that a second signal can still be heard); when the writer thread drops the `Instance`, it writes `released` after the last write, and the process exits with 0. A read-only command releases at once and exits with 130. Any other command fails at its next write ("fotela is stopping") and releases on exit. A second signal exits at once with 130, without releasing, and the next open waits one lifetime. This uses tokio's `signal` feature (which adds `signal-hook-registry`, MIT/Apache-2.0; the user agreed 2026-11-29).

**`serve` with a lost lease.** It checks once a second. When the lease is lost, it says why, stops the writer thread (waiting at most 5 s, since the thread may hang in the mount), and exits with 1. It does not take the lease again and does not fall back to `flock`. `watch run` does the same. The release does not wait for the heartbeat thread to finish (it may hang in a `hard` mount), and a lost lease never gets `released` written.

| Case | Local disk | Lease mode |
|---|---|---|
| Refused while a writer runs, on the same machine | 250 ms | 250 ms (the `flock` gate) |
| Refused while a writer runs, on another machine, with a server that does not honour locks | — | At most one heartbeat interval (20 s) |
| Opening again after `kill -9` | At once | One lifetime (60 s) plus at most one read |
| Opening again after Ctrl-C | At once | At once (released) |

**Switches for tests** (none of them is for users): `lease_ttl_ms` in `FOTELA_DEBUG_TUNING` (the heartbeat, the read time limit and the watchdog are all derived from it; the lifetime for users is a constant 60 s); `flock=none` in `FOTELA_DEBUG_FSTYPE`; `FOTELA_FAILPOINT=<point>:pause=<ms>` (pause there for a while, then go on; used to send a signal halfway through a write).

**Where it differs from the OpenSpec `design.md`**: the fence has one more kind, "stopping" (signals use it so that the release comes after the last write); the index-epoch pair of files is kept in lease mode too (above); a reader refuses to open a directory with no lease record yet; a file left in a watched folder is reported as failed rather than skipped (the next start tries it again, which is exactly what the process that takes over needs); the release does not join the heartbeat thread.

**Tests.** Unit tests in `lease.rs` test the observing rules in memory with a fake clock, and the heartbeat, the watchdog and a race for the same epoch on real files with a 0.6 s lifetime; there are tests in `fotela-store` and in `fotela-core/tests/lease.rs`; `crates/fotela/tests/lease.rs` sends real signals and a real `kill -9` to the real executable. Measured on 2026-11-30 (macOS arm64): the three lease test programs each ran 20 times in a row while a release build was running, with 0 failures; the long `equivalence` run passed (release build, 1281 s while the machine was running other tests; it usually takes about 1000 s), so with the writer thread's loop and the store's fence changed, "live index equals rebuilt index" still holds (that run predates the last changes to the release and the signals, which are reached only in lease mode, which the long run does not use). On Linux (an OrbStack Debian container, arm64, run as root) the lease tests and signals passed; the only failure was the root-only `crash.rs` test of §29.7.

**Loopback NFS** (task 8.1, 2026-11-30): `scripts/test-nfs.sh` (Linux, root, needs the kernel NFS server running) exports a new temporary folder over NFSv4 to localhost (a `sync` export) and mounts it twice, both `hard,vers=4.1,actimeo=1`, the second with `nosharecache` added (each mount has its own cache, standing in for a second machine). It runs `crates/fotela/tests/nfs.rs` with `FOTELA_TEST_NFS=works`, and at the end, whether the tests passed or failed, it unmounts, unexports and deletes. The tests do not pretend: there is no `FOTELA_DEBUG_FSTYPE`, `statfs` recognises NFS by itself, `auto` chose the lease by itself, and the probe at open runs against the server. 4 tests: import on NFS, `serve`, view an original, `verify --full`; a second `serve` is refused and names the first; takeover through the second mount after `kill -9` (the reader, after waiting a full lifetime, refuses because the index is not one it has seen; the writer takes over and rebuilds); SIGTERM releases, and a restart is quick. In a throwaway OrbStack Debian virtual machine (arm64, kernel 7.2.12, Rust 1.100.1 installed with rustup) they passed 10 runs in a row, about 3 s each. **Found**: through the same mount, `flock` refuses the second process in 0.25 s; through the second mount with `nosharecache` (the same kernel), `flock` does not conflict and only the lease keeps them apart: refused in 0.78 s with a 3 s lifetime (within one heartbeat, as required). On the Unraid of §29.5, `flock` does conflict between two real machines, so this is how two mounts in one kernel behave, not NFS in general; it happens to let the lease be tested on its own on a real NFS. Without `FOTELA_TEST_NFS` these 4 tests print `NOT TESTED` and pass (this is what CI's Linux does; this file compiles only on Linux); with it, and a folder that is not on NFS, they fail.

**This section's commands were run once** (task 8.5, 2026-11-30, loopback NFS in the same virtual machine, mount options as in §29.6 plus `noatime`): `init` and `library create` without `FOTELA_CACHE` are both refused, naming `FOTELA_CACHE`; `FOTELA_CACHE` on NFS is refused; opened as in §29.6, the mode is recorded as `lease`, and import and `serve` work; while `serve` runs, `status` is refused, naming the host and process of `fotela serve`; Ctrl-C exits with 0 and writes `released`, and the `status` after it opens in 0.14 s; `status` after `kill -9` waited 61 s, saying about every 10 s whom it was waiting for; with a new cache, a reader refuses and asks for a writing command first, `repair` rebuilds, and after that a reader opens; `FOTELA_FS_CHECKS=strict` passes; `FOTELA_LOCK=flock` set explicitly is refused because the recorded mode is `lease`; after `mode` is deleted and the mode switched to `flock`, an open with `auto` is refused and the file is untouched, and after `mode` is deleted again the next open is `lease` again; after `.fotela-lock/` and the cache are deleted (standing in for a restore from a backup), the next open rebuilds, and `verify --full` gives 0 errors and 0 warnings.

**Acceptance on real machines** (task 8.6, 2026-11-30, the user agreed). The data was on an Unraid user share (NFS 4.1, `hard,vers=4.1,actimeo=1,noatime`; `shfs` on the server side, and the export is `async`). Machine 1 was a Proxmox host (x86_64, release build, over the LAN); machine 2 was an OrbStack virtual machine on the Mac (arm64, debug build, over Tailscale). Each had its own cache, the lifetime was the real 60 s, and all pictures were synthetic:

| What was done | What was measured |
|---|---|
| Machine 1: `init`, create a library, import 100 files (6.3 MiB) | The default settings give `lease`; the import took 0.98 s |
| Machine 1 runs `serve`; machine 2 runs `serve`, `verify`, `status` | All exit with 2, in 0.93, 0.43 and 0.39 s, naming the process and start time of `fotela serve` on machine 1 |
| `kill -9` the `serve` on machine 1; machine 2 runs `repair` with an empty cache | It took over and rebuilt after 65 s; the 100 timeline items (ids and names) are the same on both sides; `verify --full` 0 errors 0 warnings |
| Machine 2 imports 40 files (320 MiB); with 8 staged, its own firewall drops every packet to Unraid for 150 s | Machine 1 took over 160 s after the cut, **when the network had already been back for 10 s**, so the next row was done as well |
| The same (with 6 staged), dropping packets for 330 s | Machine 1 took over **154 s** after the cut, while machine 2 was still cut off; 12 s after the network came back, machine 2's import exited with 2, saying the lease was lost and nothing more is written |
| After that | 100 originals, 100 sidecars, an empty staging folder; `verify --full` 0 errors 0 warnings |

**A holder cut off from the network takes longer than one lifetime**: 154 s = about 90 s for the server to drop its lock + 60 s of observing. Until 88–93 s after the cut, every open on machine 1 was refused by the `flock` gate, naming the import that was already cut off; Unraid's `nfsv4leasetime` is 90 s, which matches. Also, machine 1's first open after the cut hangs: in the second cut it hung about 59 s before it was refused, with the kernel stack in `nfs4_do_open` (opening a file, the client retrying for the server's answer); in the first cut the log shows it spent 99 s before it started observing. **Which file it hung on, and why the server made it wait, was not investigated** (a guess: recalling machine 2's delegation). After both cuts the data was intact; the only effect seen was how long it had to wait.

**Not measured this time**: when the network was cut, machine 2's import was still staging and **had not committed a single file**, so "cut off halfway through writing a sidecar or appending to the journal" was not tried; `serve` was idle at the `kill -9`; that machine 2's watchdog closes the fence at 30 s was seen only in its result (the import failed), not in its timing; the cut was on machine 2's side (machine 1's new mount shares its connection to Unraid with other programs' mounts, so it could not be cut there); a server restart and a holder losing power were not tried. The import exit code 0 that the script reported in the first cut was the script's mistake (it took the exit code of `date`); the 2 in the second cut was the real one.

**Not built, not verified:**
- Signals have been tested only on Unix; Windows has only Ctrl-C, and it is not tested.
- Whether a 60 s lifetime is enough (a slow NFS server may need 90 s, open question 2), and whether the reader lease is worth it (open question 3): there is no real data for either.
- SMB uses the lease all the same, but whether its `create_new` is atomic across clients was not measured (open question 4).

---

