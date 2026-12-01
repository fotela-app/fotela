# Tasks

The design was approved by the user on 2026-12-01. Each item names its brief in `briefs/`.

## 1. Tool

- [x] 1.1 (brief 01) `scripts/fetch-restic.sh` for the five targets, pinned checksums; the licence list of the binary [leader]
- [x] 1.2 (brief 02) Find, check the version, run with a cleared environment, read JSON, kill; `FOTELA_TEST_BACKUP`; CI on three platforms [sonnet]

## 2. What a backup is

- [x] 2.1 (brief 03) `backup.json`, tags, golden tests [leader]
- [x] 2.2 (brief 04) Store: the files of a backup, the cut, the snapshot pair with `--parent` [leader]
- [x] 2.3 (brief 05) Push under the exclusive lock; complete or incomplete; killed at each step (failpoints) [sonnet]
- [x] 2.4 (brief 06) External libraries as an option; the folder unchanged before and after [sonnet]

## 3. Getting it back

- [x] 3.1 (brief 07) `list`, `verify`, `prune` (the removal tried with old snapshot times) [sonnet]
- [x] 3.2 (brief 08) `restore`: empty target, `--at`, `--external-to`, `watch.json` set aside, index equal to the source's [sonnet]

## 4. Server and page

- [x] 4.1 (brief 09) Backup in `serve`: the writer job, progress, emptying waits, lease and shutdown [leader]
- [x] 4.2 (brief 10) Three routes, the route table tests, the limits on the folder, the throttle [sonnet]
- [x] 4.3 (brief 11) The screen: folder, password, external option, start, progress, last backup and its problems [sonnet]
- [x] 4.4 (brief 12) Browser walk [haiku]

## 5. Drills and docs

- [x] 5.1 (brief 13) A timed restore drill on a clone of the acceptance library, numerically [leader]
- [ ] 5.2 (brief 13) Times at 100,000 synthetic assets: first, second, interrupted and continued; loopback NFS [leader] (done on a local disk; loopback NFS not run: no Linux machine with a kernel NFS server at hand)
- [x] 5.3 (brief 13) Chinese docs: `docs/design.md` (a new section), plan 3.14, D11 and the P6 line, `HANDOFF.md`, `CLAUDE.md` (commands, the eight things), `openspec/config.yaml`, the proposals of `backup-remote-backends`, `export-restore-and-scrub` and `release-packaging` (the restic bundle, signed again on macOS) [leader]
- [x] 5.4 (brief 13) The whole suite, clippy, fmt, `cargo deny check`, the page's checks, `openspec validate backup-local-directory --strict` [leader]
