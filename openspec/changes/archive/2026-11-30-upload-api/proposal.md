# Proposal

> Written 2026-11-29 from a discussion with the user (plan v1.5, 3.2 and 3.17). The upload route moves here out of `push-to-server`, which keeps `fotela push` and encrypted staging for P5. Approved in shape on 2026-11-29; briefs are written only after the design below is approved.

## Why

No route accepts a file. The phone apps' first job is automatic backup (plan D4, P9), and from iOS 26.1 Apple's background upload extension sends photos on the app's behalf, even with the phone locked. That extension decides the interface's shape: one resource per request, the body is the file's bytes and nothing else, the app reads only response headers, and it resumes an interrupted upload only when the server supports the IETF resumable-upload protocol, announced with a `104 (Upload Resumption Supported)` interim response. The page and `fotela push` will use the same interface later.

## What Changes

- Versioned upload routes, the first routes a client not shipped with the server relies on:
  - `OPTIONS /api/v1/libraries/{slug}/uploads`: the preflight, `200` with `Upload-Limit`.
  - `POST /api/v1/libraries/{slug}/uploads`: the body is the file. The server creates an upload resource, sends one `104` naming it, writes the body straight into the library's staging folder, and on completion imports it through the writer thread as a staged file, so its bytes are written once. The outcome (asset id, imported or already there or held) is in response headers, and in a JSON body as well.
  - `HEAD`, `PATCH`, `DELETE /api/v1/uploads/{id}`: ask how much arrived, continue from there, cancel.
  - `POST /api/v1/libraries/{slug}/has`: which of these content hashes the library lacks, and which were purged.
- Resumable from the start (the user's choice): the draft protocol's client-driven part (create, `HEAD` for the offset, `PATCH` to continue) for every client, and a real `104` for Apple's.
- hyper cannot send a 1xx response from a server (`proto/h1/role.rs` turns one into a 500), so `serve` wraps each connection: a custom axum `Listener` whose stream lets the upload handler write the `104` head onto the socket before hyper writes the final response, as hyper itself writes `100 Continue`.
- Live Photos: a client marks the two resources of one asset with a group key and a part count; the server keeps the first in staging until the second arrives and imports both as one unit, so they pair as `import` pairs a picture with its video. A half whose partner does not arrive within 24 hours is imported alone.
- An uploaded asset's sidecar records `sources: [{kind: "upload", at}]`. Which account and device uploaded it goes to the server's log only.
- The route table gains a body kind, so the JSON check moves from the guard to the routes that take JSON; every existing route keeps it, `POST /api/devices` included.
- Uploads in progress are `u-` files in `originals/<slug>/.staging/`, which `clear_staging` now leaves in place at open.
- Purged content is never brought back by an upload, and the hash query reports it as purged.
- `CLAUDE.md`'s "`serve` writes five things only": the third item becomes imports from watched folders or uploads, with upload bodies received into staging.

Out of scope:

- The page's upload screen (`pwa-upload`), `fotela push` and encrypted staging (`push-to-server`), the phone apps (P9).
- Recording the uploading account or device in the library.
- Several `104` responses carrying progress.
- HTTP/2, and TLS in the binary (a reverse proxy terminates it, as today).

design.md section 11 (the frozen on-disk format): not touched. `kind: "upload"` is a new value of an existing field; uploads in staging are not truth.

## Capabilities

### New Capabilities

- `upload`: getting a file from another device into a library over HTTP.

## Impact

- `crates/fotela/src/serve.rs`, `auth.rs`: the routes, the table's body kind, the guard.
- `crates/fotela/src/interim.rs` (new): the connection wrapper that sends the `104`.
- `crates/fotela/src/upload.rs` (new): the upload handlers.
- `fotela-store`: uploads in staging (`u-` files), `clear_staging`, finding an original by hash.
- `fotela-core`: importing uploads from staging; the sweep.
- `docs/design.md` (a new section 30), `HANDOFF.md`, `CLAUDE.md`, the plan's 3.2.
- No new dependency.
