# Design

## Context

`serve` holds the data directory exclusively, so nothing else can back up beside it. Truth is `originals/` and `meta/` plus three documents at the data root (`instance.json`, `config.toml`, `watch.json`). While `serve` runs, sidecars are only added (imports) or removed (emptying the trash); `merge`, `reextract`, `scan` and `repair` need it stopped. An original exists before its sidecar does.

### Measured with restic 0.20.0 (macOS arm64, 200 to 500 synthetic files, local disk; checksum checked, signature not)

- `--files-from-raw` with relative paths restores to the same relative tree; two snapshots restored into one folder gave the data back byte for byte.
- **When the list of files changes, restic picks no parent and re-reads everything** (203 of 203 "new", though it stored only the 3). With `--parent <snapshot>` it read only the 3 new ones. So fotela always names the parent.
- A byte changed with size and modification time kept was still noticed (as "changed") and the damaged version stored. So a damaged original does enter the next snapshot.
- A listed file that is missing: a snapshot is made without it, exit code 3.
- Killed with SIGKILL during a first backup: no snapshot, and the next run stored everything again (it had run 3 s; how much a longer run keeps was not measured). It left a lock: `backup` still worked, `forget --prune` exited 11 until `unlock`. `check` complained of the lock.
- `forget --group-by '' --keep-tag held --keep-within …` accepts held snapshots. `forget <id> --prune` by id removed exactly that one (a snapshot dated two months earlier with `--time`). Wrong password: exit 12. A flipped byte that hit a file of folder records was reported by plain `check`; `check --read-data` exited 1. (A flipped byte of photo data under plain `check` was not tried.)
- `tag` gives a snapshot a new id. `restore` gives the whole relative path back, also when all files are in one folder. Errors of `check` are JSON lines on standard error.
- `--insecure-no-password` works; with `--no-cache` nothing is written to the home folder. No repository: exit 10.
- The official macOS binary is 37 MB unpacked, ad-hoc signed. Not tried: Windows, Linux, NFS.

## Goals / Non-Goals

**Goals:** a timed restore drill on a clone of the acceptance library; no downtime for a backup; a damaged source never costs the last good copy.

**Non-Goals:** as in the proposal's out of scope.

## Decisions

**1. restic as a bundled separate program, official release, pinned by SHA-256** (the user). Looked for in `FOTELA_BACKUP_TOOL_DIR` when set, otherwise `fotela-backup/` beside the executable, never on `PATH`; used only when it reports the pinned version. Run with a cleared environment (no `RESTIC_*` or cloud variables reach it), `--no-cache`, local repositories only. Nothing is downloaded by fotela.

**2. Optional password** (the user). Without one, `--insecure-no-password`: whoever holds the disk can read the backup. With one, it is stored in `backup.json` (owner-only permissions on Unix), because the button needs it; it guards the backup, not the source. It is passed in restic's environment, never on a command line, and is never printed or answered. The screen and the command say that losing it loses the backup and that it must be kept somewhere else too. Changing or adding one later is not in this change.

**3. `backup.json` is an instance document** `{v, dir, repo_id, external, password?}` and is not backed up, so a restored copy does not push into the original's backup.

**4. Setting the folder on the page** (the user), with limits (the user): an administrator's session, that account's password again (through the login throttle), an existing folder that is empty or holds a repository tagged with this `instance_id`, no overlap after resolving links with the data directory, the cache, an external root or a watched folder; refused when there is no account and under `--no-login`. A folder is never created. Every later push needs the repository with the recorded `repo_id` there, so an unmounted share is an error, not a new backup on the local disk.

**5. A backup is two snapshots, the second being the commit point.** *files*: the originals and sidecars, and sealed journal segments. *cut*: the current journal segment, `library.json`, the trash run documents, `accounts.json`, the three root documents. Both carry the instance id and a backup id as tags. A backup without its cut does not exist for `list` and `restore`; its data is used again or pruned.

**6. Order.** (a) A writer job copies the files of the cut into a private folder under the cache, and names the sealed segments. (b) Sidecars are listed, with no lock: an asset imported since is simply included. (c) Originals are taken from those sidecars. (d) *files* is pushed, then *cut*. Emptying the trash waits while a backup runs (no other thing purges under `serve`); the daily timer tries again. `fotela backup push` does the same under the exclusive lock.

**7. Damage and loss in fotela's own libraries.** Originals never change, so each one that restic reads (it names them: new or modified) is hashed against its sidecar, and one that is absent or of another size is found before the push. The first backup therefore reads every original twice. A backup with any such problem and no recorded purge is *incomplete*. The snapshot is still made: everything else in it is worth having. Metadata that vanished would take an original out of the list unnoticed, so what the last *complete* backup (not the parent, which may already be without it) has below `meta/` is listed and compared: sidecars, sealed segments, whole libraries. A sidecar that is gone is explained by a purge whose content hash starts with the hash in its name; anything else unexplained makes the backup incomplete. Healing: put it back from a backup, or `fotela rebuild` and `fotela repair --adopt-orphans` (an import alone takes the photo for a duplicate while the index still knows it). `backup push --accept-gone` accepts a loss. Known limit: content that was purged, deliberately imported again, and whose sidecar is then lost is taken for purged.

**7a. What an incomplete backup keeps** (changed 2026-12-01 in the review of 05; the approved design held only the last complete backup, by a tag). That was not enough: a photo imported after it, backed up into an incomplete backup and then lost, would have gone with that one after 30 days. Now, while the newest backup is incomplete, nothing from the last complete one onward may be pruned, and nothing at all when none is complete. That follows from the tags `complete` and `incomplete` alone, so no snapshot is ever tagged afterwards.

**8. 30 days** (the user) counted from each backup. `prune` is a dry run without `--apply`; fotela chooses whole backups by their tags and times and gives restic the snapshot ids (`forget <ids> --prune`, tried), so that a pair never loses one half; the newest backup and the newest complete one always stay, and 7a. Nothing is pruned when a snapshot is dated before its parent (the clock went back: restic's `parent` gives the real order), when a time cannot be read, or when the folder holds backups of two instances; the 30 days count from the earlier of the newest backup and now. `serve` never prunes. So a purged photo leaves the backup 30 days after the last backup that held it, when someone prunes.

**9. External libraries** (the user): off by default. When on, the files their sidecars name go into a third snapshot per library. The folder is only read. Files edited, moved or removed there are the person's doing, so decision 7 does not apply: they are reported and kept 30 days. They are restored only with `--external-to <dir>`, into `<dir>/<slug>/`; `external_root` is not changed.

**10. Restore** goes into an empty or new folder, `--at` choosing a backup (default: the newest; an incomplete one is said to be so). `watch.json` becomes `watch.json.restored` and its folders are listed (the user). The index is rebuilt by opening; the command ends with what `verify` finds, and `--full` hashes the originals.

**11. `verify`** is `restic check`, and with `--full` `--read-data`; it needs neither the data directory nor a stopped server. It proves the repository is whole; that the contents are right is proved by a restore and `fotela verify --full`.

**12. Stale locks.** restic's own lock is left to it, except that a lock made by this computer whose process is gone is removed before a push (restic's `unlock` rule). A lock from another computer is reported.

**13. Layering.** `fotela-store` enumerates and runs restic; above it there are no paths. The trait for a target is small, so a remote adds an address and credentials.

**14. Routes** (administrators, unversioned like the other administration routes): `GET /api/backup`, `POST /api/backup/folder`, `POST /api/backup/start`. State is in memory plus `backup list`; a restarted server reads the last backup from the repository. A lost lease or a stopping server kills restic.

## Open Questions

- The license list of the official binary (task 1.1) could bring a decision back to the user.
- The real target (the user has not decided). Tried on a local disk and loopback NFS; restic advises against repositories on SMB from Linux.

## Risks / Trade-offs

- Photos in a backup cannot be opened with a file manager. Accepted by the user.
- A forgotten password makes the backup useless. Optional, and said in both places where it is set.
- A stolen administrator session cannot set the folder without the password, but can start a backup into the folder already set.
- An interrupted first backup of a large library may repeat much work; measured in 5.2.
- A backup holds account documents (password hashes, token hashes).
