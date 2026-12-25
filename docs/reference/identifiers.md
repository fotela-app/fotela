---
title: Identifiers
status: current
last_reviewed: 2026-12-01
applies_to: [crates/fotela-protocol/src/]
---

# Identifiers

## 3. Identifiers

Fixed in P0. They cannot change after that.

| Name | What it is | Format | Where it is stored | What refers to it |
|---|---|---|---|---|
| `instance_id` | One data directory | ULID | `instance.json` | The backup tags (§34), the cache folder `<cache>/<instance_id>/` (§29) |
| `library_id` | One library | ULID | `meta/<slug>/library.json` | All data inside the library |
| `slug` | The library's folder name | `[a-z0-9-]{1,32}`, cannot change after the library is created | Same as above | Disk paths only |
| `asset_id` | One asset (what the user sees as "one photo") | ULID, generated at the first import | sidecar | Albums, tags, shares, and every operation in the journal |
| `content_hash` | The plaintext content of one blob | BLAKE3-256, 64 hex digits | sidecar | Deduplication, checks |
| `blob_id` | The file name in encrypted mode | Keyed BLAKE3 of the content hash, see [Appendix A](encrypted-format.md) | Paths in encrypted mode only | The storage layer only |
| Locator | What the storage layer uses to find a blob | An opaque string, see §4.2 | sidecar | The core layer passes it on unchanged |

Two identifiers were added after P0, in the account document `meta/system/accounts.json`, whose
v1 format is only added to (§11): `account_id` (one account, a ULID; the journal's actor
`user:<account_id>` refers to it, §27) and `device_id` (one device logged in to an account, a
ULID, §28).

**Why `asset_id` is not simply the `content_hash`**

- One asset can have several blobs (a Live Photo is a picture plus a video; RAW+JPEG is two files).
- Albums and shares must refer to something stable. `asset_id` is written in the sidecar, so it does not change when the database is rebuilt. If each rebuild generated new ids, every reference in the journal would break.

**The time part of a ULID is the import time**, not the capture time. It only guarantees uniqueness and a rough order. It carries no business meaning.

**Assets and blobs** [A7]

- An asset has 1 to n blobs, each with a role: `primary`, `live_video`, `raw`, `edited`.
- `content_hash` is unique within a library. Importing the same file into the same library again creates no new blob and no new asset (§6.3).

---

