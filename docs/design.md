---
title: Where the design sections went
status: current
last_reviewed: 2026-12-01
applies_to: []
---

# Where the design sections went

The design used to be one document with numbered sections. Code comments, OpenSpec changes and
older docs cite those numbers as "design §N" (for example `design §29.9`). Each section now lives
in the file below and keeps its number in its headings, so §29.9 is the heading `### 29.9` in
`architecture/locking.md`. New topics get files of their own and no number; see
[AUTHORING.md](AUTHORING.md) and the [index](README.md).

| § | Topic | File |
| --- | --- | --- |
| 0 | Assumptions A1–A8 | [architecture/overview.md](architecture/overview.md) |
| 1 | Goals and what fotela does not do | [architecture/overview.md](architecture/overview.md) |
| 2 | Overall architecture | [architecture/overview.md](architecture/overview.md) |
| 3 | Identifiers | [reference/identifiers.md](reference/identifiers.md) |
| 4 | The storage layer's interfaces | [architecture/storage.md](architecture/storage.md) |
| 5 | The on-disk format (plaintext mode) | [reference/on-disk-format.md](reference/on-disk-format.md) |
| 6 | Write order and crash recovery | [architecture/write-order-and-recovery.md](architecture/write-order-and-recovery.md) |
| 7 | The index (SQLite) | [architecture/index.md](architecture/index.md) |
| 8 | Commands (P0) | [reference/commands.md](reference/commands.md) |
| 9 | Dependencies | [reference/dependencies.md](reference/dependencies.md) |
| 10 | Outline of the later phases | [plan.md](plan.md) §4 (the survey it came from is not published) |
| 11 | What must never change after P0 | [reference/what-must-never-change.md](reference/what-must-never-change.md) |
| 12 | Testing | [guides/testing.md](guides/testing.md) |
| 13 | Three walkthroughs | [architecture/walkthroughs.md](architecture/walkthroughs.md) |
| 14 | Questions settled before P0 | [decisions/2026-11-25-before-p0.md](decisions/2026-11-25-before-p0.md) |
| 15 | P0: state and open items | [plan.md](plan.md) §6 (the notes it came from are not published) |
| 16 | The first P1 slice: the server and the read-only timeline | [architecture/serve.md](architecture/serve.md) |
| 17 | HEIC decoding | [architecture/heic.md](architecture/heic.md) |
| 18 | DNG thumbnails | [architecture/dng.md](architecture/dng.md) |
| 19 | Video thumbnails | [architecture/video.md](architecture/video.md) |
| 20 | Takeout metadata and time zones | [architecture/takeout-and-time-zones.md](architecture/takeout-and-time-zones.md) |
| 21 | Re-extracting metadata, and picture sizes | [architecture/reextract.md](architecture/reextract.md) |
| 22 | How `serve` writes the journal: the write API and the time-zone picker | [architecture/serve-writes.md](architecture/serve-writes.md) |
| 23 | Merging assets, pairing by content identifier, Live Photo video | [architecture/merge-and-live-photos.md](architecture/merge-and-live-photos.md) |
| 24 | External libraries | [architecture/external-libraries.md](architecture/external-libraries.md) |
| 25 | Verification on each platform | [architecture/platforms.md](architecture/platforms.md) |
| 26 | Watched folders | [architecture/watched-folders.md](architecture/watched-folders.md) |
| 27 | Accounts, login and per-library grants | [architecture/accounts.md](architecture/accounts.md) |
| 28 | Listening beyond this computer, and device tokens | [architecture/listening-and-devices.md](architecture/listening-and-devices.md) |
| 29 | File systems without reliable locks | [architecture/locking.md](architecture/locking.md) |
| 30 | The upload API | [architecture/uploads.md](architecture/uploads.md) |
| 31 | The interface for clients that do not ship with the server | [architecture/app-interface.md](architecture/app-interface.md) |
| 32 | The web page: a static single-page app | [architecture/web-page.md](architecture/web-page.md) |
| 33 | The trash and emptying it | [architecture/trash.md](architecture/trash.md) |
| 34 | Backup | [architecture/backup.md](architecture/backup.md) |
| Appendix A | The encrypted mode's format | [reference/encrypted-format.md](reference/encrypted-format.md) |
