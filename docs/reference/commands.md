---
title: Commands (P0)
status: current
last_reviewed: 2026-12-26
applies_to: [crates/fotela/src/main.rs, crates/fotela/src/search_cli.rs, crates/fotela/src/migrate_cli.rs, crates/fotela/src/originals_cli.rs]
---

# Commands (P0)

## 8. Commands

Each command and its options are in `crates/fotela/src/main.rs` (`backup` in `backup_cli.rs`, `faces` in `faces_cli.rs`, `search` in `search_cli.rs`, `migrate` in `migrate_cli.rs`, `originals` in `originals_cli.rs`);
`fotela <command> --help` prints them. [Running fotela](../guides/running-fotela.md) shows them
in use.

| Command | What it does |
|---|---|
| `fotela init <data-dir> [--encrypted]` | Creates the data directory and writes `instance.json`. With `--encrypted` everything in it is encrypted, in a draft of the format ([the encrypted mode](../architecture/encrypted-mode.md)): the first line of standard input is the passphrase, 16 characters or more, and without one nothing is made; the recovery code is answered once. Refused on Windows |
| `fotela passphrase change`, `passphrase reset --recovery-code` | Sets another passphrase of an encrypted data directory. Standard input holds the current one, or the recovery code, and the new one on the next line, without which nothing changes |
| `fotela library create <slug> [--name …] [--external <dir>]`, `fotela library list` | Creates a library; with `--external`, one whose originals stay in `<dir>` and are never written to (§24). Lists the libraries. While `serve` runs, an administrator creates one from the page (§24.6) |
| `fotela import <path> --library <slug>` | Imports a folder recursively, or a single file. It only copies and never changes the source folder; it does not follow symbolic links; it skips hidden files. Refuses an external library |
| `fotela scan --library <slug> [--full] [--accept-empty]` | Indexes the folder of an external library (§24). While `serve` runs, an administrator scans from the page, as a job (§24.6) |
| `fotela watch add <dir> --library <slug> [--delete-after-import]`, `watch list`, `watch remove <dir>`, `watch run [--once]` | Watched folders (§26) |
| `fotela account create <login> [--name …] [--admin [--no-password]] [--outside-id <id>]`, `account password <login>`, `account tie <login> <id>`, `account list` | Accounts (§27); the password is read from the first line of standard input; `--no-password` makes the first administrator without one, to be set with `operator first-link`; `account password` sets a new one and signs the account's devices out. `--outside-id` and `account tie` have a [sign-in service](../architecture/outside-sign-in.md) sign the person in, with no password here; `account password` ends that |
| `fotela device list [--login …]`, `device revoke <device_id>` | The devices logged in to accounts (§28) |
| `fotela migrate --from takeout <dir> --library <slug> [--apply]` | Moves in from another photo service: the photos of its export, with the albums and what the service knows of them. A check unless `--apply` is given ([importing](../architecture/import-sources.md)) |
| `fotela takeout <dir> --library <slug> [--apply]` | Fills in missing metadata from Google Takeout sidecars (§20) |
| `fotela time-zone <zone> --library <slug> [--from D] [--to D] [--apply]` | Turns capture times recorded in UTC into local times (§20) |
| `fotela reextract --library <slug> [--apply]` | Rewrites sidecars written by an older metadata extractor (§21) |
| `fotela merge <picture-id> <video-id> --library <slug> [--apply]` | Makes one asset out of a picture and its video (§23) |
| `fotela trash add\|list\|empty`, `fotela restore` | The trash, see §33 |
| `fotela backup set\|unset\|push\|status`, `backup list\|verify\|prune\|restore --from <dir>` | Backup, see §34. The second group reads the backup folder alone and needs no data directory. `restore` of an encrypted one asks for the passphrase of the day of the backup, or with `--recovery-code` for the recovery code |
| `fotela verify [--full] [--library <slug>]` | Checks, see §8.1 |
| `fotela rebuild` | Rebuilds the database from `meta/`, see §8.2 |
| `fotela repair [--adopt-orphans] [--library <slug>] [--pair-live-photos [--apply]]` | Runs the start-up recovery once and reports it (§6.4); `--adopt-orphans` also adopts orphan originals; `--pair-live-photos` also merges the two halves of Live Photos imported apart (§23) |
| `fotela faces status\|detect\|clear --library <slug>` | Faces ([faces](../architecture/faces.md)): how many photos have been looked at and with which model; look at the rest now, as `serve` does in the background, saying how far it came; remove what was found (never what a person decided). Exits 2 when the helper or the model cannot be used |
| `fotela search status\|install\|index\|query\|clear` | Search by description: the model packs the `fotela-search` helper knows and which is installed, and how many photos of each library have their vector; install a pack from its files (each checked against its SHA-256) into `db/models/`; give every photo of a library its vector now (`--threads`, by default half the processors), as `serve` does in the background; the photos that best match a description, with `--from`, `--to`, `--person`, `--album`, `--tag`, `--favorite` and `--limit`; remove a library's vectors under every model. Only while no server runs. Exits 2 when the helper or the pack cannot be used, and `index` when the helper is shared by several households (`[search_helper]` in `config.toml`): it takes no photos |
| `fotela status` | For each library: the number of assets, of assets in the trash, of files, the space used, the number of albums, the journal sequence number |
| `fotela serve [--port N \| --listen <addr> [--origin <url>…] [--trust-proxy <ip>…]] [--no-login] [--empty-trash]` | The web server and the page (§16, §28, §32); while it runs it is the only process using the data directory. Without a listening flag it listens where `config.toml` says, else on `127.0.0.1:8470` (§28.9). It prints which settings `config.toml` fixes, and does not start when it names one that does not exist ([fixed settings](../architecture/fixed-settings.md)) |
| `fotela listen set --port N \| --listen <addr> [--origin <url>…] [--trust-proxy <ip>…]`, `fotela listen show` | Saves where `serve` listens from its next start, in the `[serve]` table of `config.toml`, refused as `serve` would refuse it; `show` says what is saved, or the default, and the URL that reaches it from this computer (§28.9). The page changes it too, while `serve` runs |
| `fotela operator state` | Asks the running server for its version, its health, the room photos and backups take, the last good backup and the last failure, on the socket `[operator]` in `config.toml` names; it tells nothing of what is in a library ([the operator channel](../architecture/operator-channel.md)). Linux and macOS |
| `fotela operator first-link` | Has the running server make the link with which the first administrator sets their password: once, for 24 hours, and only while its one account has never had one. A new link replaces the one before |
| `fotela operator reload` | Has the running server read `[operator]` in `config.toml` again: with `look_only = true` nothing in a library can be added, changed or deleted, and everything can be looked at and downloaded, until it is `false` and read again |
| `fotela originals check --endpoint <url> [--region <r>] --bucket <b> [--folder <f>] --key-file <file>` | Tries whether an S3-compatible storage does what keeping originals there needs ([the client](../architecture/storage.md#45-the-client-for-s3-compatible-storage)). The key file has two lines, the id and the secret. Exits 1 when the storage will not do, and 2 when it cannot be asked. Needs no data directory. Not in `--help` yet: originals cannot be kept in such a storage so far |
| `fotela originals status` | Asks the storage which originals it has and says how many are only in the data directory, before that directory goes to another server. Exits 1 while there are any, and 2 when the storage cannot be asked. While `serve` runs, Administration › System and `fotela operator state` say it |
| `fotela originals take-over` | Makes the folder in the storage this data directory's: for a data directory that was copied to a new server without its `.fotela-lock/`. The server that had it ends within a minute, or when the file it is sending has gone, and deletes nothing there any more. Stop it first where you can |
| `fotela debug dump` | Prints the canonical dump of the database (§8.2) |
| `fotela debug routes` | Prints every route of `serve`, what it needs (§27.3), the setting that can close it ([fixed settings](../architecture/fixed-settings.md)), and whether it goes on while the server is [look only](../architecture/operator-channel.md) |
| `fotela debug op --library <slug> <op> <args-json> [--op-id …]` | Submits one operation to the journal, with actor `user:local`, for development and tests. People change things through the page and `POST /api/v1/libraries/<slug>/ops` (§22), and through the commands above |

The data directory is given with `--data <dir>` or the environment variable `FOTELA_DATA`.
Where its index and thumbnails live and how it is locked are set by `FOTELA_CACHE`,
`FOTELA_LOCK` and `FOTELA_FS_CHECKS` (§29). `FOTELA_MEMORY_DIR` names the folder in memory where the
photos of an encrypted data directory are decoded on Linux.

Exit codes: 0 success; 1 a problem found in the data (`verify` or `backup verify` found errors, a file could not be read during an import, a sidecar could not be used during a rebuild, `backup push` made an incomplete backup); 2 a usage or environment error. Every command supports `--json` output, for scripts.

### 8.1 What verify checks

| Check | Default | `--full` |
|---|---|---|
| The account document can be read (`accounts-unreadable`) | ✓ | ✓ |
| Every blob a sidecar lists exists, with the right size (in an external library: `external-missing`, `external-changed`) | ✓ | ✓ |
| The blob's content hash matches the sidecar | A 1% sample | All |
| Every original has a sidecar (finds orphans; not in an external library, where a file no sidecar lists is only not scanned yet) | ✓ | ✓ |
| Sidecars can be parsed, and no `asset_id` repeats | ✓ | ✓ |
| No content is listed by two sidecars (`duplicate-content`) | ✓ | ✓ |
| Each sealed journal segment matches the hash in the next segment's header | ✓ | ✓ |
| Journal sequence numbers are continuous, with no gap | ✓ | ✓ |
| The database's number of assets and `applied_seq` agree with `meta/` | ✓ | ✓ |
| The database's canonical dump is the same as the result of "rebuild now" (§8.2) | — | ✓ |

The output lists each problem and the locators it affects. `verify` is read-only and repairs nothing; in lease mode it writes only its own reader record under `.fotela-lock/` (§29.9).

**Errors and warnings**. Only errors make the exit code 1. The warnings below, except the last three, are states that "the writer fixes on its own at its next start":

| Warning | Meaning |
|---|---|
| `index-behind` | The journal has records the database has not applied yet |
| `index-stale` | Another cache or computer wrote to the data directory since this index was brought up to date, or the last open stopped partway (§29.3) |
| `interrupted-import` | An import did not finish; the database may lack a few assets |
| `interrupted-merge` | A merge did not finish (`.merging` is still there); when only the kept asset was written and the stub not yet, the same video is listed by two sidecars, and a separate `duplicate-content` error is reported |
| `unfinished-purge` | An asset the journal purged still has files that were not deleted |
| `torn-journal-tail` | The end of the current segment holds a record that was not fully written |
| `no-index` | The database does not exist, or is of the wrong version |
| `unknown-op` | The journal has an operation this version does not know |
| `invalid-op` | A journal record holds a known operation with arguments that cannot be used; replay skips it |
| `library-offline` | The folder of an external library cannot be reached; its files were not checked (§24) |

When `index-behind`, `index-stale`, `interrupted-import`, `interrupted-merge` or `no-index` is present, `--full` skips the "compare with a rebuild" check, because the results are bound to differ. It also skips it when `--library` names one library.

How the sample works: each original falls, by its hash, on a fixed day out of 100 days. So running the default `verify` once a day covers the whole library once every 100 days.

**In steps** (`fotela-core/src/verify.rs`, OpenSpec `admin-console` D7). A verify is a `VerifyRun`, so that `serve` runs it as a job beside its writes (`POST /api/admin/verify`, [serve](../architecture/serve.md)); `fotela verify` runs the same steps in one thread, so the two find the same things. `Instance::verify_begin` reads the account document; one `step` per library checks, in one go, what must be consistent: the journal, the sidecars, a plain library's originals by size, the orphans and the index counts. `read` then looks at originals apart from the instance, a part at a time: an external library's folder (whether it can be reached, then each file's size) and every original to hash (originals never change once written, so reading them while others write is safe). `finish` reports what `read` found only for an original its sidecar still lists, so an original purged in the meantime is not a finding, and then compares the index with a rebuild. In `serve` the steps and `finish` are writer jobs and `read` is not, so a hash of a large library, or a share that hangs, holds up the job and not the writes.

### 8.2 The rebuild algorithm

1. Create `index.db.rebuild` under `db/`, and create the tables.
2. For each library: list the sidecars sorted by key, and write the assets, blobs and EXIF-layer fields of each one. For a stub (`merged_into`), record an alias.
3. Replay the journal in order from the first record (there are no checkpoints, see §5.4). When the replay reaches an `asset.purge` and the asset's files are still there, delete the files first (§6.5).
4. For each asset, resolve the value in effect by source priority.
5. Record each library's `applied_seq`, and commit.
6. Rename `index.db.rebuild` to `index.db` atomically.

**A rebuild is a deterministic function of the truth files**: rebuilding the same `meta/` twice gives logically identical databases. "Logically identical" is defined by the **canonical dump** (`fotela debug dump`):

- Every table decided by sidecars and the journal is printed sorted by its natural key. `external_seen` (which files a scan read, §24), `watch_seen` and `watch_baseline` (§26, §33.5) and `feed_head`, `feed_change`, `feed_open` (what changed when, §31) do not come from the truth files, or depend on the order of writes, and are not in the dump.
- Internal auto-increment numbers do not appear: `tag_id` is replaced by the tag's comparison key.
- Tags that no asset refers to are not printed. A live database can keep empty tags after assets are purged; a rebuild never makes them.
- All other tables (including `purged`, `applied_op`, `library.applied_seq`) are printed whole.

The two core tests of P0:

- After any sequence of operations, "the database updated live all along" and "the database rebuilt now" have the same canonical dump.
- Two rebuilds have the same canonical dump.

**One way in**: a sidecar becomes rows through one function only (`fotela_index::put_sidecar`), and a journal record changes rows through one function only (`fotela_index::apply_record`). Live import, live operations, applying at start and full rebuild all call them, and that is why the two tests above hold.

Performance target: a rebuild of 100,000 assets in under 1 minute (JSON parsing and batch inserts only; no original is read). It is measured with `cargo run --release -p fotela-core --example bench -- rebuild <assets> <records>`. On 2026-11-27 it was measured to decide whether to add checkpoints (M-series Mac, release build; both runs ended with "the rebuilt index is the same as the live one"):

| Assets | Journal records | Rebuild |
|---|---|---|
| 100,000 | 100,001 | 17.28 s |
| 100,000 | 1,000,001 | 28.09 s |

Measured again on 2026-11-30, after the stamping of §31 was added: 19.61 s and 38.90 s (§31.3).

Replaying one record takes about 12 µs, and putting 100,000 sidecars into the index takes about 16 s. At 1,000,000 records the journal is still less than half of the rebuild, and checkpoints would save at most that part. **The threshold is the one minute above (decided by the user on 2026-11-27): both numbers are inside it, so checkpoints are not built.** They will be considered when a rebuild takes more than a minute (§5.4). Applying at start was not measured on its own: `Instance::open` replays from `applied_seq + 1`, and when a group of operations is submitted, the index is updated in one transaction that is committed only after the journal append succeeds. So what is left unapplied at start is only the one group a crash left; a missing index or one of the wrong version takes a full rebuild, which is the numbers in the table above.

---

