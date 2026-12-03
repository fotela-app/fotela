---
title: Uploads
status: current
last_reviewed: 2026-12-02
applies_to: [crates/fotela/src/upload.rs, crates/fotela/src/interim.rs, crates/fotela-core/src/upload/]
---

# Uploads

Design §30, OpenSpec `upload-api`. `crates/fotela/src/upload.rs` holds the routes under `/api/v1/` (`OPTIONS`/`POST libraries/{slug}/uploads`, `GET`/`HEAD`/`PATCH`/`DELETE uploads/{id}`, `POST libraries/{slug}/has`): one file per request, the body is the file's bytes, the outcome in response headers (`Fotela-Outcome`, `Fotela-Asset`), resumable by the IETF draft (`HEAD` for the offset, `PATCH` from it). hyper cannot send a 1xx from a server, so every connection is an `InterimStream` (`crates/fotela/src/interim.rs`, a custom axum `Listener`; handlers get `Peer` as connect info instead of `SocketAddr`), through which the upload handler queues one `104 (Upload Resumption Supported)`, only for a request that carries `Upload-Complete`, `Upload-Incomplete` or `Upload-Draft-Interop-Version` (nginx 1.31 as a reverse proxy takes an upstream `104` for the final answer, so the real answer is lost or, over HTTP/2, the stream is reset; it can send any code of its own and forwards only `103`; Caddy passes it). A body is received by a spawned task (a disconnect drops the handler), which records the offset in the state file on every end and every 16 MiB; a newer request on the same upload stops it first. Uploads are staged files: `fotela_store::UploadArea` (bytes and state as `u-` files in the staging folder, which `clear_staging` keeps), `fotela_core::upload::Desk` for the handlers, and on the writer `Instance::complete_upload` → `import_uploads`, which feeds the import's own batches without a copy (`ImportSource::Upload`, sources kind `upload`); the content hash goes into the state before anything moves and the state is removed only after the sidecars and index, so `adopt_upload` can give an original committed before a crash its sidecar. A Live Photo's halves share `Fotela-Group` + `Fotela-Parts: 2` (same library and account) and are imported as one unit. Purged content is refused (`422`) and `has` lists it as purged. The route table has a body kind per route (`json`, `file`, `empty`): only `json` routes check `Content-Type`; `OPTIONS` is still a change, and the preflight is a route for devices. `Where::Upload` makes `auth::decide` answer 404 to anyone but the upload's creator. Tuning: `upload_pair_wait_ms`, `upload_abandon_ms`, `upload_sweep_every_ms`, `upload_recent_ms`. Not tried with a real iPhone; behind nginx Apple's background uploads get no final answer.

## 30. The upload interface

OpenSpec change `upload-api` (plan §3.2, §3.17). The first thing a phone app does is automatic backup (D4, P9). From iOS 26.1, Apple's background upload extension uploads the photos for the app, also while the screen is locked. That extension decides the shape of the interface: one request per resource, the request body is the file's bytes, the app can read only the response headers, and a resumable upload happens only when the server supports the IETF resumption protocol and sends `104 (Upload Resumption Supported)`. iOS 27 changes to the asynchronous `PHBackgroundResourceUploadJobExtension`; the server side's requirements stay the same (Apple's article has been rewritten for 27 and still asks for `OPTIONS` and `104`). The web page and the later `fotela push` use the same interface.

Decided by the user (2026-11-29): build only the server's routes (`fotela push` and the encrypted staging stay in `push-to-server`, P5; the web page's upload screen stays in `pwa-upload`); the two halves of a Live Photo are marked by the client with a group key; the library records only "this came from an upload", and which account and which device go only into the journal; build resumable upload from the start, and send a real `104`; an upload is simply a staged file, with no separate place to keep it; refuse content that was purged and list it in the answer to "which are missing"; the recommended proxy is Caddy. The rest was decided during the build and is written in the OpenSpec `design.md` (items 7 to 27).

### 30.1 Routes

All are under `/api/v1/`: these are the first routes that apps installed on phones will depend on, and the later `app-interface` sets the general rule for versions and takes these over as they are.

| Method and path | What it needs | Request body | Answer |
|---|---|---|---|
| `OPTIONS /api/v1/libraries/{slug}/uploads` | Nothing | Empty | `200`, `Upload-Limit: 107374182400` (as written in Apple's article, one number) |
| `POST /api/v1/libraries/{slug}/uploads` | Write access to this library | The file | A client that speaks the resumption protocol first gets a `104`; then `201` (imported, already there, waiting for the other half), `200` (the declared hash is already in the library; answered only after the request body has been read and thrown away), `422` (not a picture or video, purged content), `400`, `411`, `413`, `507`, `503` |
| `HEAD`/`GET /api/v1/uploads/{id}` | The account that created it, still with write access | Empty | `204`, `Upload-Offset`, `Upload-Complete`, and `Upload-Length` when it is known |
| `PATCH /api/v1/uploads/{id}` | Same | The file | Receives on from `Upload-Offset`; a wrong position gives `409` with the right position; going past the length the upload declared gives `400`; not enough free space gives `507` |
| `DELETE /api/v1/uploads/{id}` | Same | Empty | `204` |
| `POST /api/v1/libraries/{slug}/has` | Write access to this library | JSON | `{"hashes": [...]}` (at most 1000) in, `{"missing": [...], "purged": [...], "trashed": [...]}` out |

Request headers: `Fotela-Name` (required; percent-encoded UTF-8, 1 to 255 bytes after decoding, with no `/`, `\` or control character; it is used only as the original file name and never goes into a path), `Fotela-Content-Hash` (optional; BLAKE3, checked when the body is complete; if it does not match, `400` and the upload is thrown away), `Fotela-Group` and `Fotela-Parts: 2` (Live Photo), `Content-Length` (required; chunked transfer gets `411`), `Upload-Complete: ?1|?0` or the old name from Apple's example, `Upload-Incomplete: ?0|?1` (a request with neither counts as complete), and `Upload-Offset` for `PATCH`. The final answer carries these response headers: `Location` (an absolute address, taken from the `--origin` that matches the request's `Host`), `Upload-Offset`, `Fotela-Outcome` (`imported`, `duplicate`, `held`, `skipped`) and, when there is an asset, `Fotela-Asset`; the JSON body says it all again. The details of a failed import (which may contain a path inside the data directory) go only to the server's log; the answer holds one general sentence.

At most 8 request bodies are received at the same time (a `PATCH` counts too); one more gets `503` with `Retry-After: 30`. A file is at most 100 GiB. Before the first byte, the server checks how much room the disk holding the originals has left (on Unix only, `statvfs`); if it is not enough, `507`.

### 30.2 Resumable upload and `104`

**hyper cannot send a 1xx.** The server in hyper 1.13 replaces a 1xx that a handler returns with a 500 and drops the connection (`proto/h1/role.rs`). The only interim answer it writes itself is `100 Continue`, and it does that by putting those bytes into the output before the final answer. Server-side 1xx support in hyper is only a prototype that has been open since 2024-12 (PR #3815), and it must first pass a design proposal (#2426). So `serve` does the same at the connection layer (`crates/fotela/src/interim.rs`): its own axum `Listener` wraps every connection in an `InterimStream`; through the `Interim` in the connection info, a handler queues one complete interim answer and wakes the connection's task; hyper flushes the connection on every turn of its loop (`poll_loop` in `dispatch.rs`), and the bytes in the queue go out before hyper's next write. The reasons this works: every write of hyper is taken whole, so the queue always stands at the end of one of hyper's writes; while a handler runs, hyper writes at most one complete `100 Continue` for that exchange; HTTP/1.1 does not start the next exchange before the answer to this one is written; and only the upload handler sends one, before it returns.

**The result of the trial** (2026-11-29): the tests in `interim.rs` that watch the bytes on the wire passed in 30 runs in a row: one `104` and then `201`; the client received the `104` while it was still holding back half of an 8 MiB request body; with `Expect: 100-continue`, both `100` and `104` are complete and come before the `201`; the next request on the same connection and other requests get no `104`. Every connection (including the server in tests) goes through this layer, and `login.rs` and `devices.rs` take the client address from `Peer`. One more case is not covered by the reasoning above: the client pipelines the upload behind a very large answer and itself reads slowly, so hyper has already put that whole answer into its own buffer but has not yet handed it to this layer (this layer's queue makes it wait when the queue is over 256 KiB), and hyper goes on to read the next request; then a queued `104` would land in the middle of that answer. So after hyper has been told to wait and before the next flush (hyper flushes this layer only when its own buffer is empty), `send` does not queue and returns `false`, and that upload just does not get the resumption hint. There is a pipelining test (a 4 MiB answer followed by an upload, with the client not reading at first); it has never failed, and the protection is there in case.

**A `104` goes only to a client that speaks the resumption protocol**: it is sent only when the request carries `Upload-Complete`, `Upload-Incomplete` or `Upload-Draft-Interop-Version` (Apple's carries `Upload-Incomplete`). The reason is in §30.8: nginx as a reverse proxy takes a `104` that comes from upstream as the final answer (it can send any status code itself; it forwards only `103` as an interim answer), so an ordinary client that does not know this protocol would get no answer at all behind nginx. Each request gets only one `104` (Go's client accepts at most 5 interim answers), and none that carries progress.

**The position is announced only after it is on disk**: the receiving side flushes the file and then writes the position into the state file every 16 MiB and at every end of a request (a normal end, an error, being taken over by a later request, a disconnect), and `HEAD` reports only the written position; when `serve` starts, it cuts every upload that was not complete back to the position it recorded. When the client disconnects, axum drops the handler, so the request body is received by a separately started task and the handler only waits for its result; when a new request for the same upload comes (`HEAD`, `PATCH`, `DELETE`), the old one is first made to stop and record its position, and then the new one is handled (when a phone loses its network and reconnects, the server often has not noticed yet that the old connection is gone).

**"Already there" is answered after the body is read**: in the trial, when the server answered `200` early while the client was still sending 50 MiB, curl read the answer and then still reported "Send failure: Broken pipe" (direct, all 3 times), and through Caddy over HTTPS/HTTP2, one time in three it got a `502`. So when the declared hash is already in the library, the server reads the request body to the end, throws it away, and then answers `200 duplicate`; such a request makes no upload and sends no `104`, and if it breaks, the whole file is sent again.

### 30.3 An upload is a staged file

An upload that is not complete lives in the library's own staging folder: `originals/<slug>/.staging/u-<id>.upload` (the bytes) and `u-<id>.json` (the state: the account that created it, the name, the declared length and hash, the group, the time, the recorded position, whether it is complete, and the hash after it is complete). The import's own staged files start with `s-`. Each time it opens, `clear_staging` deletes only what does not start with `u-`, so a half that is waiting for the other half is still there after a restart. They are not truth: the staging folder starts with a dot, and the list of originals, `verify` and rebuild all skip it; deleting it loses only the uploads that were not yet imported, and the client sends them again (`HEAD` answers 404). Only the store layer builds these paths; the layers above get only the `UploadId` (a 128-bit random number, 32 hexadecimal characters).

After it is complete, the writer thread imports it with the import's own batches (`Instance::complete_upload` → `import_uploads`): the store layer turns it into a `Staged` (reading it once to work out the hash and length), **with no copy in the first step**, and the rest goes as before: flush, rename to the final path, sidecar, index. The bytes are written only once. The `sources` of the sidecar is `[{kind: "upload", at}]`, a new value for an existing field, so sidecar v1 does not change.

The hash is written into the state file before anything moves; the state file is deleted only after the sidecars and the index of this batch are written. This also closes the window of dying "after the rename into place and before the sidecar is written" (every import has this window): the sweep finds a state file that is complete but whose bytes are gone, first asks the index whether it has this hash (if it does, it only deletes the state file), and if not, finds the file among the originals by the first 8 characters of the hash (the video of a Live Photo is found by the file name of its picture), and gives it a sidecar the way `repair --adopt-orphans` does, with the source `upload`.

Nothing about uploads inside the writer thread is an `Err`: bytes that cannot be read are `Failed`, and a library that is gone or is an external library is `Rejected`; only a failure to write the truth is an `Err` (and the server stops, as before).

### 30.4 The two halves of a Live Photo

Apple treats the picture and the video of a Live Photo as two resources and uploads them in two requests. The client gives both requests the same `Fotela-Group` and `Fotela-Parts: 2`. The half that is complete first answers `held` and waits for the other half; when the other is complete, the two are imported as one unit and become one asset with a `live_video`, as `import` pairs them. "Is the other half complete yet" and the import are tasks of the same writer thread, so even if both halves become complete at the same time, they are not both left waiting. The group key counts only within one library and one account. If the other half does not come for 24 hours, this half is imported alone. The road not taken: import each half by itself and merge later by the content identifier (each merge rewrites two sidecars, leaves a stub, and rebuilds the index of the whole library).

When one half is already in the library (`duplicate`), the other half is imported alone: putting it into the existing asset would be a merge, which this change does not do. If the process dies between the commit of the picture and the commit of the video of a Live Photo, the two halves become two assets (a narrow window, accepted).

### 30.5 Deduplication and purged content

`has` tells the client which ones the library is missing and which ones were purged. Like a watched folder, an upload does not bring back what a person purged: purged content is answered `422 skipped` with the reason, and `has` lists it in `purged`, so the client does not send it again at every backup. To bring it back on purpose, use `fotela import` as before. Content in the trash is different: an upload puts it back, and `has` lists it in `trashed` (2026-11-30, §33.5).

### 30.6 The sweep

When `serve` starts, and every hour (`upload_sweep_every_ms`), it sweeps through the writer thread (`Instance::sweep_uploads`). At start it first cuts the uploads that are not complete back to the recorded position. An upload that is complete but not imported is imported (it died after the last byte was received and before the import, so nothing is lost). A half that has waited for the other half longer than `upload_pair_wait_ms` (24 hours) is imported alone. An upload that is not complete and has not moved for `upload_abandon_ms` (7 days) is deleted. Bytes with no state file are deleted. One that is complete but whose bytes are gone gets its sidecar added as in §30.3. The hourly sweep does not touch a complete upload that was changed within `upload_recent_ms` (1 minute); if either half of a pair was changed just now, it touches neither half. Such an upload has just been completed and its own request is about to import it; if the sweep imported it first, that request would find the upload gone and answer 500 for a photo that was imported. The sweep at start does not wait (the requests of the previous process are gone). All four times can be changed through `FOTELA_DEBUG_TUNING`, for tests. A problem with one upload is logged in one line and does not block the others.

### 30.7 Who may upload

Each route is still an entry in `table()`, and the decision is still only in `auth::decide`. The table gets one more column, "what the request body is" (`json`, `file`, `empty`): the guard used to check for every request that changes something that `Content-Type` is JSON, and now it checks only the routes that take JSON. The existing routes are all still `json` (a `GET` is recorded as `empty`), and the JSON check of `POST /api/devices` is not loosened. `OPTIONS` still counts as a change, so another website's preflight still gets `403`; the upload preflight is a "for devices" route, and a request with no `Origin` and no token (Apple's) passes. No answer carries `Access-Control-*` (a test pins this).

When an upload is looked up by id, the guard first finds its library and the account that created it, for everyone: another account, an administrator too, always gets `404`; when there are no accounts (or `--no-login` and there is no session), an upload that was created has no owner, and only a request that likewise has no account can continue it.

What `serve` writes: among the things on the list in `CLAUDE.md`, one is "imports from watched folders **and uploads**, through the writer thread and the same import pipeline; the bodies of uploads are received into the library's staging folder (`u-` files) until they are imported".

### 30.8 Through a proxy (2026-11-29, by hand)

A real `fotela serve` (debug build), Caddy 2.11.9, nginx 1.31.10, curl 8.7.1, macOS, a temporary data directory in the scratch folder:

| | Caddy (HTTP) | Caddy (HTTPS, HTTP/2 to the client) | nginx |
|---|---|---|---|
| Preflight | 200 with `Upload-Limit`; 403 for another website | Same | Same |
| Upload that speaks the resumption protocol | `104` (the reason phrase was changed to "status code 104") with the proxy's own address, then `201 imported`, for both 2 KiB and 50 MiB | Same | Forwarded the `104`, took it as the final answer (the access log records 104), then waited for a 60-second timeout, and the client got "Empty reply from server"; the server did import it |
| Ordinary upload (does not speak the protocol) | `201` | `201` | After the change, `201 imported` |
| Cut at 60%, `HEAD`, `PATCH` | — | `HEAD` answered 1450, and after `PATCH` `200 imported` | — |
| An existing 50 MiB, declared hash, no `Expect` | — | `200 duplicate` all three times, with no `104` | — |

It made no difference whether nginx had `early_hints` or not.

Later it was measured again with an upstream of a few lines of Python alone (nginx 1.31.10, raw sockets and curl). nginx can send **any** status code **itself** (`return 418` and `return 299` reach the client as they are); the problem is only in **forwarding an upstream 1xx**: except for `103` with `early_hints` turned on (forwarded as an interim answer, followed by the real answer; without it, it is dropped), any other 1xx (`104`, and `100 Continue` too) is taken as the final answer, and the real answer that upstream sends afterwards is taken as its body. What the client sees depends on the case:

| Case | What the client gets |
|---|---|
| Upstream closes the connection after it answers | `104`, then the `201` bytes forwarded as the body, which happen to be usable |
| Upstream keeps the connection (`serve` does), HTTP/1.1, buffering on (the default) | Only the `104`; after the upstream times out the connection is closed, and the `201` is lost (error log `upstream timed out ... while reading upstream`) |
| Same, `proxy_buffering off` | The `104` and the `201` bytes both arrive, and the client can parse them; but nginx thinks the body is not finished, and the connection is held until the timeout |
| HTTP/2 to the client, buffering on | `HTTP/2 104`, then the stream is reset with `INTERNAL_ERROR` |
| HTTP/2 to the client, `proxy_buffering off` | `HTTP/2 104`, then the stream is reset with `PROTOCOL_ERROR` |

A phone connecting to nginx over HTTPS is basically on HTTP/2, and no configuration helps. So: **use Caddy (or Traefik, which is also written in Go and should forward the same way; not tried) for phone backup**. Behind nginx an ordinary client works, but Apple's background upload speaks the resumption protocol, does not get the final answer, and keeps retrying.

### 30.9 Verification

- Tests cover the store layer, importing uploads and the sweep in core, `interim.rs` (the bytes on the wire), the unit tests in `upload.rs`, `tests/upload.rs` (the real binary, real sockets), `tests/crash.rs` (`upload.recorded`, `upload.completed`, `import.committed_one`, and after both halves of a Live Photo are committed; the last three each with one more run that also deletes the index), and `tests/accounts.rs` knows `{id}` when it walks every route as every kind of person; there are also tests about JSON routes and cross-site requests.
- The `equivalence` long run (release, `--ignored`) passed after this change, in 1028 seconds (import changed in its first step).
- The user looked at the paired Live Photo from the real acceptance library on the web page (a separate matter, the same day).

### 30.10 Not done, not verified

- **Not tried with a real iPhone.** The version of the protocol that Apple sends, whether it accepts an `Upload-Limit` that is a bare number (in the draft it is `max-size=`), and whether `BackgroundUploadURLBase` has to be the same as the real address must all be measured in the iOS trial (plan §5.2).
- **Apple's background upload does not work behind nginx** (§30.8). A switch that turns off resumption could be added (the preflight answers `501` and no `104` is sent), for people who can only use nginx; the user decided on 2026-11-29: use only Caddy for now, and do not add it. It has to wait until the iOS trial measures whether Apple switches to an ordinary upload when the preflight answers `501`.
- Accepted risks (each needs an account with write access): many uploads that are not complete can fill the disk up to the free space; sending slowly can hold the 8 places (there is no idle timeout).
- `fotela push`, upload staging in encrypted mode, and the web page's upload screen: not in this change.
- On Windows the free space is not checked (a write fails when the disk is full); on Windows and Linux this code runs only in CI, on every pull request.
- The `507` for not enough free space has no test (the disk would have to be really filled); the one that hides the details in the answer when an import fails has no test.
- The request body of "already there" is read and thrown away inside the handler, and does not take one of the 8 places (only the writer may use them, and each is limited by its `Content-Length`).
