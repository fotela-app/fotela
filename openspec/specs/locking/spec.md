# locking Specification

## Purpose

How a data directory is opened safely when the filesystem's locks are absent, ignored or unreliable, what the lease guarantees and costs, what opening checks, and what a local index cache requires.

## Requirements

### Requirement: One lock mode per data directory
A data directory SHALL record the lock mode of its first exclusive open and SHALL refuse a later open that asks for, or resolves to, a different mode. `FOTELA_LOCK` selects `flock`, `lease` or `auto`, and the default is `auto`. `auto` SHALL choose `flock` on a local filesystem and `lease` on NFS or SMB/CIFS, and SHALL refuse a FUSE mount and any other network filesystem. An explicit `flock` on a filesystem that is not local SHALL warn. A read-only open SHALL never record a mode.

#### Scenario: First open on a local disk with auto
- **WHEN** a new data directory on a local disk is opened with `FOTELA_LOCK=auto`
- **THEN** it opens in `flock` mode and records that mode

#### Scenario: First open on a network filesystem with auto
- **WHEN** a data directory on an NFS mount is opened with `FOTELA_LOCK=auto`
- **THEN** it opens in `lease` mode and records that mode

#### Scenario: An explicit flock on a network filesystem
- **WHEN** a data directory on an NFS mount, with a local cache, is opened with `FOTELA_LOCK=flock`
- **THEN** it opens in `flock` mode and warns that the server may not keep a second process out

#### Scenario: Auto on a FUSE mount
- **WHEN** a data directory on a FUSE mount is opened with `FOTELA_LOCK=auto`
- **THEN** the open is refused and says the mount is FUSE

#### Scenario: A recorded mode is not silently replaced
- **WHEN** a directory recorded as `lease` is opened with `FOTELA_LOCK=flock`
- **THEN** the open is refused, and the message names the recorded mode and the file that holds it

#### Scenario: Auto resolves differently after a remount
- **WHEN** a directory recorded as `flock` is opened with `FOTELA_LOCK=auto` from a mount that now resolves to `lease`
- **THEN** the open is refused, the recorded mode is unchanged, and the message says to remove the mode file while nothing runs to accept the change

#### Scenario: A local disk keeps today's locking
- **WHEN** a data directory on a local disk is opened with `FOTELA_LOCK` unset
- **THEN** it takes one exclusive lock as today, writes no lease record, runs no heartbeat, and the only new names left in the directory are the lock directory and its mode file

### Requirement: A lease holds one writer without filesystem locks
In lease mode the writer SHALL hold a lease record that it refreshes while it runs. A process SHALL treat a lease as abandoned only when it is released, or when at least three samples of its bytes spread over the whole lease lifetime, measured on its own clock, were all identical. An empty, torn or unreadable record SHALL be treated as abandoned after the same observation, never sooner. A sample that fails or is slow SHALL restart the observation.

#### Scenario: A second process while the first is running
- **WHEN** a second process opens the directory while the first refreshes its lease
- **THEN** the second is refused within one heartbeat interval, and the message names the holder's host, process and start time

#### Scenario: The holder is killed without warning
- **WHEN** the holder is killed with SIGKILL and another process opens the directory
- **THEN** that process takes over after one lease lifetime, plus at most one sample, and `verify --full` reports the library clean, with no sidecar or journal record duplicated

#### Scenario: Two processes race for an abandoned lease
- **WHEN** two processes try to take over the same abandoned lease at the same moment
- **THEN** exactly one holds the new epoch, and the other is refused

#### Scenario: An empty or torn record
- **WHEN** the newest lease record is empty or fails its integrity check
- **THEN** the next open takes over after observing it for one lease lifetime, and not before

#### Scenario: A stalled read during an outage
- **WHEN** a sample of the holder's record fails or takes longer than half a heartbeat interval
- **THEN** the observation starts again, and after three restarts the open ends with "cannot observe the lease"

#### Scenario: Waiting is visible
- **WHEN** an open is observing a record that is neither released nor yet stale
- **THEN** it prints who it is waiting for and how long it may wait, and refreshes the line while it waits

### Requirement: A writer that has lost its lease writes nothing more
Once a lease-mode writer has seen a higher epoch, or its heartbeat has not succeeded for half the lease lifetime, it SHALL refuse every further write to originals, sidecars, the journal, libraries and instance documents, and SHALL keep a watched folder's source file it would otherwise delete. Writes already handed to the operating system before that point are outside this guarantee.

#### Scenario: A tag is recorded after a takeover
- **WHEN** a process that has lost its lease tries to record a tag
- **THEN** the command fails, and the journal and the index are unchanged

#### Scenario: A watched file after the lease is lost
- **WHEN** a watched folder has the delete switch and the lease is lost before its source file is removed
- **THEN** the source file is kept, and reported as failed so that the next start tries it again

### Requirement: A writer stops when its lease is lost
A writer whose lease is lost SHALL stop and exit with an error. It SHALL not fall back to another lock mode or try to take the lease back. A running server SHALL answer no further changes and exit with status 1.

#### Scenario: A server that lost its lease
- **WHEN** a running server finds that another process has taken the lease
- **THEN** it answers no further changes, shuts down and exits with status 1

#### Scenario: No fallback
- **WHEN** a writer loses its lease on a filesystem where `flock` would also work
- **THEN** it exits instead of continuing in `flock` mode

### Requirement: A heartbeat failure stops the writer
The lease holder SHALL refresh the lease independently of request handling, and SHALL mark the lease lost when no refresh has succeeded for half the lease lifetime, even while the refresh itself is blocked.

#### Scenario: A server idle while the network fails
- **WHEN** a server has no requests and its data directory becomes unreachable on a `hard` mount
- **THEN** within half the lease lifetime it marks the lease lost and accepts no further change

### Requirement: A clean exit releases the lease at once
On a normal exit, SIGINT or SIGTERM, the holder SHALL first stop writing and then release its lease. A released lease SHALL be taken over without waiting for the lease lifetime. A second signal SHALL exit at once without releasing.

#### Scenario: Ctrl-C and restart
- **WHEN** a server is stopped with Ctrl-C and started again at once
- **THEN** the second start opens the directory in under two seconds

#### Scenario: The release comes after the last write
- **WHEN** a server receives SIGTERM while an import is being written
- **THEN** the release is recorded only after the writer has stopped, and nothing is written to the truth after it

#### Scenario: A crash is not a clean exit
- **WHEN** a server is killed with SIGKILL
- **THEN** the next start waits one lease lifetime before it opens

### Requirement: The index and thumbnails live on a local disk
`db/` and `derived/` SHALL be kept under the directory named by `FOTELA_CACHE`, in a folder of their own per data directory, or under the data directory when the variable is unset. Startup SHALL refuse, before any database is opened, when that place is on a network filesystem, and the message SHALL name `FOTELA_CACHE`.

#### Scenario: A default installation
- **WHEN** a data directory on a local disk is opened with `FOTELA_CACHE` unset
- **THEN** `db/` and `derived/` are where they are today

#### Scenario: An NFS data directory without a cache
- **WHEN** a data directory on NFS is opened and `FOTELA_CACHE` is not set
- **THEN** startup fails, and the message names `FOTELA_CACHE`

#### Scenario: An NFS data directory with a local cache
- **WHEN** the same directory is opened with `FOTELA_CACHE` on a local disk
- **THEN** it opens, serves, and keeps its index and thumbnails on that disk

#### Scenario: A cache on a network filesystem
- **WHEN** `FOTELA_CACHE` names a folder on NFS
- **THEN** startup fails before the database is opened

#### Scenario: Two data directories share a cache
- **WHEN** two data directories are opened with the same `FOTELA_CACHE`
- **THEN** each has its own index and thumbnails

### Requirement: An index another session may not have seen is rebuilt
A writer SHALL rebuild the index before serving unless the index records the epoch the data directory gives for the last writer's index (the previous lease record's in lease mode, `.fotela-lock/index_epoch` otherwise). Each writer SHALL record a new epoch in the data directory before its recovery and beside the index only after recovery completes, so a crash during recovery leaves nothing a later open trusts. Neither side recording an epoch SHALL count as matching.

#### Scenario: The data directory moves to another machine
- **WHEN** a data directory used on one machine is opened on another with an empty local cache
- **THEN** the index is rebuilt once before the library is served

#### Scenario: A cache switched on and then off
- **WHEN** photos are imported through `FOTELA_CACHE` into a data directory that has an index of its own, and the directory is then opened for writing without `FOTELA_CACHE`
- **THEN** the index in the data directory is rebuilt and shows the imported photos

#### Scenario: A directory from before epochs
- **WHEN** a data directory and its index that record no epoch are opened for writing
- **THEN** the index is not rebuilt for that reason

#### Scenario: A restart on the same machine
- **WHEN** the same machine restarts with its cache intact
- **THEN** the index is not rebuilt

#### Scenario: A reader between two writers
- **WHEN** a read-only command runs between two writer sessions on the same machine
- **THEN** the second writer does not rebuild the index

#### Scenario: A crash during recovery
- **WHEN** a writer is killed after taking the lease and before its recovery completes
- **THEN** the next writer rebuilds the index

#### Scenario: A restored snapshot
- **WHEN** a snapshot of the data directory is restored with its lock directory, and the cache is newer than the snapshot
- **THEN** the next writer rebuilds the index

### Requirement: A reader never trusts an index another session may not have seen
A read-only open SHALL write no epoch. In lease mode it SHALL carry the previous holder's index epoch forward and refuse when its cache's epoch differs. In the other modes a viewer SHALL refuse, `verify` SHALL report the index as stale, and every other read-only command SHALL warn.

#### Scenario: A reader with a stale epoch
- **WHEN** in lease mode a read-only command opens a cache whose epoch differs from the one the previous holder recorded
- **THEN** it refuses and says a writable command must run first

#### Scenario: A reader after the cache was switched off
- **WHEN** a read-only command opens the data directory's own index after a writer used `FOTELA_CACHE`
- **THEN** a viewer refuses, `verify` reports `index-stale` as a warning, and neither folder changes

### Requirement: Opening checks the filesystem's behaviour
Every exclusive open of a data directory that is not on a local filesystem, or that is in lease mode, SHALL check create-new, file fsync, rename over an existing file and directory fsync in the data root, `meta/`, `originals/` and each existing staging directory of a plain library, and SHALL leave no file behind. An exclusive open on a local filesystem in `flock` mode, and every read-only open, SHALL check nothing. An external library's folder SHALL never be touched.

#### Scenario: A local disk is not checked
- **WHEN** a data directory on a local disk is opened for writing with `FOTELA_LOCK` unset
- **THEN** no check runs and no probe file is created

#### Scenario: The check leaves nothing behind
- **WHEN** an exclusive open of a data directory on a network filesystem finishes
- **THEN** no probe file remains, and an external library's folder has the same names, sizes, modification times and bytes as before

### Requirement: Only an unsupported directory fsync may be accepted
A directory fsync refused as unsupported SHALL be a warning under `FOTELA_FS_CHECKS=warn`, the default, and SHALL stop the open under `strict`. Every other failed check SHALL stop the open, and the message SHALL name the check.

#### Scenario: An unsupported directory fsync by default
- **WHEN** the directory fsync check is refused as unsupported and `FOTELA_FS_CHECKS` is unset
- **THEN** the directory opens, and the warning names the check and the directory

#### Scenario: An unsupported directory fsync in strict mode
- **WHEN** the directory fsync check is refused as unsupported and `FOTELA_FS_CHECKS=strict`
- **THEN** the open is refused and names the check

#### Scenario: A failed rename
- **WHEN** renaming over an existing file fails
- **THEN** the open is refused and names the check, whatever `FOTELA_FS_CHECKS` says

### Requirement: Read-only opens take a reader lease
In lease mode a read-only open SHALL take a reader lease before it reads, SHALL run no check and no recovery, and SHALL release its lease when it exits.

#### Scenario: A read-only command while the server runs
- **WHEN** `verify` runs while `serve` holds the lease
- **THEN** `verify` is refused, as it is today in `flock` mode

#### Scenario: Two read-only commands at once
- **WHEN** two read-only commands try to open the same NFS directory at the same moment
- **THEN** one proceeds and the other is refused with the holder named

#### Scenario: A server cannot start under a reader
- **WHEN** `serve` starts while `verify --full` holds a reader lease
- **THEN** `serve` is refused with the reader named
