# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build push-to-server` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

> Revised 2026-11-28 (plan v1.5, section 3.17): phone apps are now a planned client. The upload interface is shared by the page, the apps and `fotela push`, is shaped by the most restrictive of them (Apple's background upload extension), and moves forward to P1; `fotela push` itself stays in P5. Still nothing here is approved.

> Revised 2026-11-29: the upload interface moved to its own change, `upload-api` (P1, the user's choice). This change keeps `fotela push` and encrypted staging, and is to be rewritten as a client of `upload-api` before it is built.

> Revised 2026-11-30: rewritten as a client of `upload-api`, which is built (PR #29). The upload routes, resumption, deduplication and who may upload are specified there and are no longer part of this change. Still nothing here is approved.

## Why

In encrypted mode a watch folder on the server would put plaintext on the provider's disk, so it is off (plan 3.8). Photos reach an encrypted server either from the page or from a computer at home: `fotela push <dir> --to <server>` (plan P5), with uploads encrypted while staged.

## What Changes

- `fotela push <dir> --to <url> --library <slug>`: walks a folder like `import`, hashes locally, asks the server which contents the library lacks, sends those through the upload interface, and reports like `import`. It continues an interrupted file when run again and marks Live Photo halves so that they pair as `import` pairs them.
- It authenticates with a device token (`listen-and-device-tokens`) and refuses any server address that is neither `https` nor loopback.
- In encrypted mode the server's upload staging is encrypted: the received bytes and the upload's state file, which today holds the file name, content hash, group and account in plain JSON.

Out of scope:

- The upload interface itself (`upload-api`), the page's upload screen (`pwa-upload`) and the phone apps (plan P9).
- TLS in `serve`: a reverse proxy terminates it, as today.
- Bringing back purged content: `fotela import` on the server stays the deliberate way.
- Syncing deletions or edits.
- Server-to-server replication.

design.md section 11 (the frozen on-disk format): not touched. Uploads in staging are not truth; how they are encrypted has to fit the format `encrypted-store` freezes (see the design's open questions).

Outbound connections: `push` is a command a person runs, and connects only to the address given. Nothing else in fotela gains an outbound connection, and `serve` still makes none.

Needs the user's decision before it is built (standing rules it comes near):

- An HTTP client and TLS in the main binary (rustls expected): dependencies and licences.
- Where the client keeps its token and the addresses of unfinished uploads: the first thing fotela would write on a computer that has no data directory.
- Security review of the client (credentials, TLS, redirects) and of encrypted staging.

## Capabilities

### New Capabilities

- `push`: sending a folder on one computer to a library on a server with `fotela push`.

### Modified Capabilities

- `upload` (added by `upload-api`, which must be archived before this change): staged uploads are encrypted in encrypted mode.

## Impact

- `crates/fotela/src/main.rs` and a new module: `push`, its HTTP client and its local state.
- `fotela-core`: the folder walk and the pairing rule of `import`, made usable without an instance.
- `fotela-store`: upload staging over the encrypted store (`upload.rs`); `fotela-core`: the sweep waits for unlock.
- `Cargo.toml`, `deny.toml`: an HTTP client and TLS.
- No new route is planned; the locked answer a push recognises comes from `encrypted-instance`.
