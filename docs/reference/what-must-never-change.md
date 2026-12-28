---
title: What must never change
status: current
last_reviewed: 2026-12-27
applies_to: [crates/fotela-protocol/src/, crates/fotela/tests/fixtures/plain-v1/]
---

# What must never change

## 11. What cannot change after P0

Changing any of the following means existing data must be migrated. P0 is finished, and the list is frozen; a change that needs to alter an item is the user's decision:

1. All identifier formats in §3.
2. Locators are opaque to the upper layers (§4.2).
3. The naming rule of plaintext mode (§5.2).
4. The meaning of the sidecar's v1 fields and its byte-stability rules, and "only the importer writes sidecars" (§5.3). A byte-for-byte test in the protocol crate guards this.
5. The envelope fields of journal records, the segment-header format, the semantics of the P0 set of operations, and the fields of `field.set` with their value shapes: the four of P0, and `rating`, added in `web-icloud-look` (2026-12-10) with the user's approval (§5.4). Byte-for-byte tests guard these too.
6. The split of what belongs to the sidecar and what belongs to the journal (the table in §5.3).
7. The commit point is the sidecar's rename (§6.1).
8. A `SidecarKey` never changes after it is created, and the meaning of stubs and aliases (§4.4, §5.3).
9. The v1 format of the account document `meta/system/accounts.json` (§27.1, added 2026-11-28): it is only added to, never changed. A byte-for-byte test guards it.
10. The backup tags, the content of the two snapshots, and v1 of `backup.json` (§34, added 2026-12-01). Byte-for-byte tests guard the tags and the document.
11. Form 1 of `originals.txt`, the list of the originals that a backup holds beside restic's files (the line `fotela originals 1`, then `<library id> <name> <length> <whole|damaged|absent> <BLAKE3 of the sealed file, or ->` for each), and the tag `copies=` of a cut (§34.8, added 2026-12-26). Old backups carry them for good. Byte-for-byte tests guard both.

Free to change: the database schema, the layout of `derived/`, command-line arguments, and every in-memory data structure.

How formats evolve: sidecars, journal records and segment headers each carry a `v`. A new field does not raise the version; the reader ignores fields it does not know. Only a change to the meaning of an existing field raises the version.

---

