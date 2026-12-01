# Design

## Context

- **No route takes a file.** `serve` imports only from watched folders, through `Writer::run` → `Instance::watch_import` → `Instance::import_units` (`fotela-core/src/import.rs:194`), which takes paths outside the data directory and runs the batches of `import`. Import pairs a picture with its video only inside one unit: exactly one still image and one video of at most `LIVE_VIDEO_MAX_MS` (`pair`, `import.rs:541`). Its sidecars record `sources: [{kind: "dir", at}]` (`import.rs:476`).
- **The store stages from a reader.** `BlobStore::stage(lib, &mut dyn Read)` copies into `originals/<slug>/.staging/s-<unique>`, hashing as it goes; `commit` hard-links the staged file to its final path and removes the staged name (a rename where hard links are not supported, `link_no_replace`, `plain.rs:308`), or finds the same content already there (`already_present`). `clear_staging` empties the folder at every open (`plain.rs:607`). Recovery after an interrupted import only re-reads sidecars (`instance.rs:532–540`): an original whose sidecar was never written stays an orphan, which `verify` reports and `repair --adopt-orphans` imports. The blob listing that `verify`'s orphan pass and rebuild walk skips every name starting with `.` under `originals/<slug>/` (`PlainStore::list`, `plain.rs:555–561`, `hidden` at `:73`), and a locator with a dot-part is refused (`plain.rs:228`).
- **Who may do what is decided in one place.** Every route is an entry of `serve.rs` `table()` (`auth::Route { method, path, needs, from }`); `auth::decide` is the only decision. The guard (`serve.rs:615`) treats every method but GET and HEAD as a change and refuses a change whose `Content-Type` is not `application/json` (`refuse_not_json`, `serve.rs:506`), for a device token and a session alike. A session's change must also come from the own page (`Origin` in the list and `X-Fotela-Request: 1`, `refuse_foreign_page`, `serve.rs:492`).
- **Errors inside the writer.** `Writer::run` stops the writer for good on any error but `Error::Rejected` (`writer.rs:113–131`). `import_units` turns a file that cannot be read into `FileOutcome::Failed` and skips content that was purged (`import.rs:331–336`, `per_file`); only a failure to write the truth is an `Err`, and then the server stops, as for every write (the `write-api` requirement "The server stops when it can no longer record").
- **hyper cannot send an interim response.** hyper 1.13's server encoder turns a 1xx response into a 500 and closes (`proto/h1/role.rs:400–417`); the only interim response it writes is the automatic `100 Continue`, by appending its bytes to its write buffer before the final head (`proto/h1/conn.rs:411–416`). Server-side 1xx support is a prototype (hyperium/hyper#3815, open since 2024-12) waiting on a design proposal (#2426). `serve` speaks HTTP/1.1 only (axum features `http1`).
- **Apple's requirements** ("Uploading asset resources in the background", read 2026-11-29; the article now describes iOS 27's `PHBackgroundResourceUploadJobExtension` and still these): one upload job per resource, to a `URLRequest` the app builds; the app reads only `responseHeaderFields`; the system sends `OPTIONS` to the upload endpoint and expects `200` with `Upload-Limit`, or `501` for no resumption; during each upload the server must send `104 (Upload Resumption Supported)` with `Location`, then the final response (`201` with `Location` and `Upload-Offset` in Apple's example). Apple's example request carries `Upload-Incomplete: ?0`, an early draft's name.
- **Proxies.** Phones reach `serve` through a reverse proxy that terminates TLS (design §28). Go's reverse proxy forwards every 1xx since Go 1.19 but its client stops after 5 of them (caddyserver/caddy#5616), so Caddy and Traefik pass one `104`; nginx can send any status of its own, but as a proxy forwards only an upstream `103` as interim (`early_hints`, 1.29.0) and takes any other 1xx, `104` and `100` included, for the final answer.

## Goals / Non-Goals

**Goals:**

- A phone's background upload, a browser and a future `fotela push` put a file into a library with one interface, and an interrupted upload continues where it stopped.
- An uploaded file becomes exactly what importing it locally gives, through the same import code and write order.
- A Live Photo uploaded as two resources becomes one asset.
- Nothing is stored for anyone who may not write to the library.

**Non-Goals:** the page's upload screen; `fotela push`; encrypted staging; recording the uploader in the library; HTTP/2; TLS in the binary; progress `104`s.

## Decisions

Decisions 1 to 6 were made by the user on 2026-11-29; 7 onwards are the leader's.

**1. A change of its own, server routes only.** `push-to-server` keeps `fotela push` (which brings an HTTP client and TLS) and encrypted staging for P5; `pwa-upload` keeps the page.

**2. The client groups a Live Photo's halves.** Each request may carry `Fotela-Group` and `Fotela-Parts: 2`; the server keeps the first complete half in staging and imports both as one unit when the second completes. Chosen over importing each and merging later, because a merge rewrites two sidecars, leaves a stub and rebuilds the whole index, once per pair.

**3. The library records only that an asset was uploaded**: `sources: [{kind: "upload", at}]`, a new value of an existing field, so sidecar v1 is unchanged. The account and device are written to the server's log.

**4. Resumable from the start**, with a real `104`, rather than whole-file uploads first.

**5. The `104` comes from a wrapper around each connection, not a fork of hyper** (decision 10).

**6. The documented proxy is Caddy**: behind nginx uploads work but Apple's background uploads do not resume.

**7. Versioned paths from the first route.** These are the first routes an installed app depends on, so they start under `/api/v1/`; `app-interface` sets the general rule and the version route, and adopts these as they are.

**8. An upload is a staged file that arrives over the network** (the user's choice, over a separate holding area). Its bytes are written straight into the library's staging folder as `u-<id>.upload`, beside `u-<id>.json` (its state); import's own scratch files there keep the `s-` prefix. The body is streamed by the receiving task (decision 22), never held in memory and never on the writer thread. When it is complete, the store turns it into a `Staged` (reading it once for its hash and length), and the writer thread imports it with the import's own batches: flushed, committed to its final path like any staged file, sidecar, index. The bytes are written once.

**9. `clear_staging` keeps uploads.** At every open it removes only what is not an upload (`s-` files and anything unrecognised) and leaves `u-` files; a half waiting for its partner survives restarts as long as the library does. Uploads are not truth: the staging folder is a dot-folder, which the blob listing, `verify` and rebuild already skip, and deleting it loses only uploads not yet imported, which their clients then send again (a `HEAD` answers 404).

**10. The interim response is written by the connection, before hyper writes anything else.** `serve` binds through a custom axum `Listener` whose stream (`InterimStream`) wraps the `TcpStream`, and a connect-info type that carries the peer address and a handle to that stream (it replaces `ConnectInfo<SocketAddr>` in the handlers that use it). The handle's `send(head)` queues complete header bytes, and the stream writes them to the socket ahead of hyper's next bytes. This is sound because:
- the stream accepts each `poll_write` buffer whole or not at all, so what it has queued always ends where one of hyper's writes ended;
- while a handler is running, the only bytes hyper writes for that exchange are the complete `HTTP/1.1 100 Continue\r\n\r\n` (when the request asked for it), and an HTTP/1.1 connection does not start the next exchange before this one's response is written;
- the head is written only from the upload handler, before it returns its response.
- a pipelined request can reach its handler while hyper still holds the end of an earlier, large answer (the stream made it wait); the head would then land inside that answer. So `send` queues nothing and returns `false` from the moment a `poll_write` was left waiting until hyper next flushes the stream (it does so only with its own buffer empty); that upload only misses its `104`.
A raw-socket test checks the bytes on the wire for each case (with and without `Expect: 100-continue`, a keep-alive request after an upload, a request that is not an upload), so a hyper upgrade that changes this behaviour fails the test. Spike (task 0.1, 2026-11-29, `crates/fotela/src/interim.rs`): the wrapper needs only to queue the head and wake the connection's task, because hyper flushes the connection on every turn of its loop (`dispatch.rs:191–194`, `io.rs:281–282`); it shares no socket with another task. Six wire tests pass, 30 runs out of 30: one `104` then `201`; the `104` read while the client still holds back half of an 8 MiB body; `100 Continue` and `104` both whole before `201`; no `104` on the next request of the connection or on another request. Through Caddy 2.11.9 (curl 8.7.1): plain HTTP and HTTPS with HTTP/2 to the client both deliver the `104` with its `Location`, for 1 MiB and 50 MiB bodies. Caddy rewrites the reason phrase (`104 status code 104`) and, when the client asked `Expect: 100-continue`, answers `100 Continue` itself and passes hyper's on as well; clients go by the code. If a later hyper breaks the tests, `OPTIONS` answers `501` (Apple then uploads whole files and does not resume) and the rest of the change stands.

**11. One `104` per request, only to a client that speaks the protocol**, with `Location` and, when the request named one, the same `Upload-Draft-Interop-Version`. Progress `104`s are left out: Go's client accepts at most 5 interim responses. Only a request carrying `Upload-Complete`, `Upload-Incomplete` or `Upload-Draft-Interop-Version` gets it (added after brief 09): nginx 1.31 relays an upstream `104` as if it were the final answer and treats the real one as its body: with buffering on (the default) it is dropped at the upstream timeout, and to an HTTP/2 client the stream is reset whatever the buffering, so a plain client behind nginx would otherwise never be answered.

**12. Both names for completeness.** `Upload-Complete: ?1` (current draft) and `Upload-Incomplete: ?0` (Apple's example) both mean the request carries the end of the file; a request with neither is complete. `Upload-Offset` is required on `PATCH`; its `Content-Type` is `application/partial-upload` or absent.

**13. A length is required.** `POST` and `PATCH` need `Content-Length` (or `Upload-Length` with an incomplete `POST`); a chunked body is refused with 411. The declared total is checked against free space on the originals' filesystem before the first byte (507, Unix only; elsewhere a full disk fails the write), and against `Upload-Limit` (100 GiB).

**14. The guard checks a body kind per route, instead of JSON for every change.** `auth::Route` gains `body: Body::{Json, File, Empty}`. Every existing entry is `Json`, so nothing it accepted or refused changes, `POST /api/devices` included. `File` routes skip the JSON check and keep every other one (a session still needs the own page; a token still needs no `Origin`). `OPTIONS` stays a change, as today, so a browser's preflight from another site is still refused (403) everywhere; the only `OPTIONS` route, the preflight, is a route for devices (`from: page or device`), which a request with no `Origin` and no token passes, as Apple's does, and it answers without credentials and with no CORS headers. (Making `OPTIONS` a method that changes nothing was tried in brief 04 and turned that 403 into a 405, which `no_other_site_is_granted_cross_origin_access_by_a_preflight` caught.) A test pins that no answer of this server carries an `Access-Control-*` header, since the token path's defence against other sites is that a browser never gets a preflight granted.

**15. An upload belongs to the account that created it.** Its id is 128 random bits (hex, from `getrandom`); `HEAD`, `PATCH` and `DELETE` on it need that account and, still, writer access to its library. Anything else is 404, decided in `auth::decide` like a library the account cannot see.

**16. The newer request wins.** A `HEAD`, `PATCH` or `DELETE` on an upload whose earlier request is still being received stops the earlier one (its bytes so far are flushed and recorded) and then proceeds, because a phone that lost its connection reconnects before the server notices.

**17. An offset is reported only once it is durable.** The receiving task flushes `u-<id>.upload` and records the offset in the upload's state file (written whole, through `atomic_write`) every 16 MiB and when a request ends, cleanly or not. `HEAD` reports the recorded offset; at `serve` start each upload is cut back to it.

**18. A known hash is not stored again.** A `POST` with `Fotela-Content-Hash` naming content the library already has is answered `200` with `Fotela-Outcome: duplicate` and the asset, and its body is not written anywhere. The answer comes after the body has been read to its end and discarded, not before: in the spike (0.1) an early `200` to a client still sending 50 MiB was read by curl, but curl then failed with "Send failure: Broken pipe" (directly, 3 runs of 3), and through Caddy over HTTPS/HTTP2 one run in three got `502` instead. Such an upload gets no `104` and no upload resource; interrupted, it is simply sent again. With a hash that is not there, the body is received and the hash checked on completion; a mismatch discards the upload (400).

**19. Uploads are swept** at `serve` start and every hour, through the writer: each `u-<id>.upload` is cut back to its recorded offset (start only); complete uploads not yet imported are imported (a crash between the last byte and the import loses nothing); a complete half whose partner has not completed within 24 h is imported alone; an incomplete upload untouched for 7 days, and a `.upload` without its state file, are removed. The hourly sweep leaves a complete upload alone when it, or its partner, changed less than `upload_recent_ms` (1 minute) ago: its own request is about to import it. A complete upload's state file whose `.upload` is gone is decision 27. At most 8 bodies are received at once across the server; the next gets 503 with `Retry-After: 30`.

**20. Nothing about an upload stops the writer.** `import_uploads` returns one outcome per upload; an upload whose bytes are missing or unreadable is `Failed`, a library that no longer exists or has become external is `Error::Rejected`. As for any import, only a failure to write the truth is an `Err` (the server then stops, which is the existing rule). The pattern to copy is `watch/apply.rs`.

**21. Purged content is skipped, and `has` says so** (the user's choice, 2026-11-29). Like a watched folder, an upload never brings back what a person purged: it is answered `422` with `Fotela-Outcome: skipped` and the reason. `has` returns `{"missing": [...], "purged": [...]}`, so a client stops offering a purged photo instead of sending it on every backup. `fotela import` stays the deliberate way to bring purged content back.

**22. Receiving runs apart from the request.** When a client disconnects, axum drops the handler's future, so code after its receive loop never runs. The body is therefore received by a spawned task that owns the `u-<id>.upload` file; the handler only waits for it. That task flushes and records the offset on every exit (end of body, error, cancellation by a newer request, disconnect), and is the one a newer request stops (decision 16).

**23. Pairs are completed on the writer thread.** The check "is the other half complete?" and the import of the pair are one `Writer::run` job, so two halves that finish at the same moment cannot both be held. A group key is scoped to (library, account): the same key from another account or for another library is another group.

**24. Owners without accounts.** A request that is `Identity::Open` (no accounts exist, or `serve --no-login` and no session) creates uploads without an owner, and only such requests may continue them (everything is open in that state, as today). An account never reaches an upload without an owner, and an `Open` request never reaches an account's.

**25. `Location` is absolute.** It is built from the `--origin` whose host matched the request's `Host` (its scheme included), or from `http://` and the `Host` for a loopback name, because Apple's example is absolute and `serve` usually sits behind a proxy.

**26. Nothing new is written until the first upload.** The staging folder already exists for any library that imported something and is created on demand otherwise; a server that never receives an upload writes nothing it did not write before (the tests that pin what `serve` writes stay as they are).

**27. An upload's state file outlives its bytes until the sidecar is written.** The import removes `u-<id>.json` only after the batch's sidecars and index are written; `commit` has by then moved the bytes to their final path. The state file records the content hash once the upload is complete. A crash after `commit` and before the sidecar leaves a state file whose bytes are gone; for an upload whose client was still waiting, the client sends it again and `commit` finds it `already_present`, but a half already answered `held` would not come back. So the sweep, finding such a state file, asks the index whether an asset has that hash (if so it only removes the file), and otherwise asks the store for the original with that hash (`find_original(lib, hash)`: the final name ends in the hash's first eight characters, so it lists names and compares full hashes of the few that match) and writes its sidecar through the path `repair --adopt-orphans` uses, with sources kind `upload` and the name from the state file.

### Routes

| Method and path | Needs | Body | Answer |
|---|---|---|---|
| `OPTIONS /api/v1/libraries/{slug}/uploads` | nothing | Empty | `200`, `Upload-Limit: 107374182400` (Apple's form, a bare number) |
| `POST /api/v1/libraries/{slug}/uploads` | writer on the library | File | one `104`, then `201` (imported, duplicate after receipt, or held), `200` (known hash, after the body was read and discarded), `422` (not a photo or video, with why), `400`, `411`, `413`, `507`, `503` |
| `HEAD /api/v1/uploads/{id}` | the upload's account, writer | Empty | `204` with `Upload-Offset`, `Upload-Complete`, `Upload-Length` when known, `Cache-Control: no-store` |
| `PATCH /api/v1/uploads/{id}` | the upload's account, writer | File | as `POST` from its offset; `409` with the right `Upload-Offset` on a mismatch, nothing appended |
| `DELETE /api/v1/uploads/{id}` | the upload's account, writer | Empty | `204`, the upload's files removed |
| `POST /api/v1/libraries/{slug}/has` | writer on the library | Json | `{"missing": [...], "purged": [...]}` for `{"hashes": [...]}`, at most 1000 |

Request headers: `Fotela-Name` (required on `POST`: the file's name, percent-encoded UTF-8, at most 255 bytes decoded, no `/`, `\` or NUL), `Fotela-Content-Hash` (optional, BLAKE3 hex), `Fotela-Group` (optional, 1 to 64 of `[A-Za-z0-9._-]`), `Fotela-Parts` (with a group: `2`; anything else is 400). Response headers on the final answer: `Location`, `Upload-Offset`, `Fotela-Outcome` (`imported`, `duplicate`, `held`, `skipped`), `Fotela-Asset` (when there is one). The JSON body repeats them.

The page reaches these routes with its session, from its own page, like any change; an app with its device token.

### Uploads in staging

`originals/<slug>/.staging/u-<id>.upload` (the bytes) and `u-<id>.json` (`v`, account id, name, declared length, group, parts, created and updated times, recorded offset, complete, and the content hash once complete). Only the store builds these paths; `fotela-core` and `serve` hold an `UploadId`. The store's new methods: create, append at an offset, record the state, read the state, cut back to the recorded offset, list, turn a complete upload into a `Staged`, remove, and `find_original`; `clear_staging` leaves `u-` files. In lease mode (later, `lockless-filesystems` phase B) the writing ones are fenced like every other writing method.

### Importing

`Instance::import_uploads(lib, units)` takes complete uploads in units (a pair is one unit), turns each into a `Staged` through the store, and runs the import's batches from there (stage one skips the copy; everything after it is unchanged) with the sources kind `upload`. One outcome comes back per upload, and the state files are removed after the batch's sidecars and index are written (decision 27).

A duplicate half of a pair (the picture already in the library) is answered `duplicate`; its partner is imported alone. Joining it to the existing asset would be a merge, which this change does not do.

### `serve`'s rule

`CLAUDE.md`, "`serve` writes five things only", third item, becomes: imports from configured watched folders and from uploads, through the writer thread and the same import pipeline, and the bodies of uploads, received into the library's staging folder (`u-` files) until they are imported.

## Risks / Trade-offs

- **The connection wrapper depends on how hyper writes.** It is a small file with a raw-byte test; if a hyper release changes what it writes during a handler, the test fails and the `104` can be switched off (`OPTIONS` answering `501`) until it is fixed.
- **Apple's exact dialect is unverified.** The interop version Apple sends, whether it parses a bare-number `Upload-Limit` or the draft's `max-size=`, and whether `BackgroundUploadURLBase` must equal the real address are for the iOS trial (plan 5.2). The server's side is shaped to follow Apple's article literally.
- **`push-to-server` also adds a capability named `upload`**, with requirements written before this change. Its delta is to be rewritten as a client of this one (or folded into it) before it is built; until then the two must not both be archived.
- **The client must choose the group key.** A client that sends halves without one gets two assets; `fotela repair --pair-live-photos` still joins them.

## Open Questions

- None that block the briefs. The three Apple questions above are answered by the iOS trial and change only header values.
