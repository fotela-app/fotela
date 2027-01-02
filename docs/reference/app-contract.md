---
title: The app contract
status: current
last_reviewed: 2027-01-01
applies_to: [crates/fotela/src/serve.rs, crates/fotela/src/similar/, crates/fotela-core/src/similar/, crates/fotela/src/resources.rs, crates/fotela/src/collect.rs, crates/fotela/src/invitations.rs, crates/fotela/src/sharing.rs, crates/fotela/src/family.rs, crates/fotela/src/admin.rs, crates/fotela/src/interface.rs, crates/fotela/src/upload.rs, crates/fotela/src/devices.rs, crates/fotela/src/device_code.rs, crates/fotela/src/login.rs, crates/fotela/src/archive.rs, crates/fotela/src/faces.rs, crates/fotela/src/guest.rs, crates/fotela/src/auth.rs, crates/fotela-core/src/view.rs, crates/fotela-core/src/detail.rs, crates/fotela-core/src/changes.rs, crates/fotela-protocol/src/journal.rs, crates/fotela/tests/app_interface.rs]
---

# The app contract

This is what a client that does not ship with the server may rely on: the phone apps, `fotela
push`, a page served from elsewhere. It is written for someone who works in another repository
and cannot read this one's code. The routes, fields and status codes here were read from the
handlers and the tests on 2026-12-02, and the error formats and the upload answer were checked
against a running server. How each part works inside the server is in the architecture docs
linked at the end of each section.

A client follows four rules:

1. Ask `GET /api/v1` first, and use only the versions and features it lists.
2. Log in as a device and send `Authorization: Bearer <token>` on every request. Never send a
   cookie as well.
3. Ignore fields and kinds of change it does not know. Send only the fields named here, because
   a request body with an unknown key is refused.
4. Decide by the status code and the error's `code`, and by the named fields (`outcome`,
   `Retry-After`). Never decide by the text of `error`, because that text is for people and
   may change. A code the client does not know means what its status means.

## The promise

- The promise covers the `/api/v1` routes below, the upload routes, `/t/` and `/o/`.
  It starts with the first phone app release, or with the first page deployed outside the
  server, whichever comes first. Before that, shapes may still change.
- Within one version, only routes, fields, query parameters and kinds of change are **added**.
  The meaning of what exists does not change.
- One exception was made, for security, on 2026-12-21: the administrator's routes that give power
  over the server away need `current` (under [Accounts](#accounts)). An app that does not send it
  gets 400 `current_needed` there (403 `sign_in_again` for an account with `outside`), and
  everything else works as before. Letting such an app
  through would leave the gap open, because anyone can leave a field out.
- The server answers the current version and the one before it.
- Not in the promise: the unversioned `/api/…` routes (setup, time zones, watched folders,
  backup). They serve the page that ships with the server.
- `version_1_answers_have_exactly_these_fields` in `crates/fotela/tests/app_interface.rs` pins
  every answer field by field.

## Talking to the server

**Discovery.** `GET /api/v1` needs nothing and answers:

```json
{ "versions": [1], "limits": { "timeline": 500, "changes": 500 },
  "features": ["timeline", "ops", "uploads", "assets", "changes", "months", "collections", "sharing", "archive", "jpeg", "faces", "server", "found", "search", "similar"] }
```

It does not give the software version, the libraries or the accounts. A feature word appears
when its routes exist, and words are only added. `months` is the month routes; `collections`
the albums, tags, favourites, collections and `/batch`; `sharing` the albums shown outside their
library (`/api/v1/shared`, `/api/v1/people`, `/api/v1/albums/…`, and the operations
`album.share`, `album.grant`, `album.revoke`); `archive` an album as a ZIP; `jpeg` the JPEG
copy; `faces` people and faces (the face routes below, `person=`, the asset's `faces`, and
`/t/{asset_id}/face`); `server` the server's resources for an administrator (below); `found`
the asset ids in the answer of `has` (below); `search` finding photos by describing them
(`/api/v1/libraries/{slug}/search` and `…/search/state`, below); `similar` the groups of similar
photos and settling them (`/api/v1/libraries/{slug}/similar` and its `…/similar/…` routes,
below).

**TLS.** `serve` does no TLS. A reverse proxy in front of it does. Use Caddy or Tailscale serve
for phones; both forward the upload `104`. nginx turns the `104` into a final answer, so Apple's
background upload never gets its real answer behind nginx
([uploads](../architecture/uploads.md) §30.8).

**Host.** The server answers only names it was started with (`--origin`) and loopback names.
Any other `Host` gets 403.

**Answer conventions.**

- Every JSON answer is an object.
- A field that is not known is **absent**, never `null`. The one exception is
  `GET /api/v1/server`, whose figures are always there and `null` while not known.
- A boolean that is false is often absent too (`live_video`, `favorite` on a timeline item).
  Read an absent boolean as `false`.
- Times are text. `captured` is the wall-clock capture time, `YYYY-MM-DDTHH:MM:SS`, with no
  zone. Times that mark an event (`imported_at`, `trashed_at`, `created`) are UTC.
- Ids are text. Treat every id, cursor and position as opaque.
- Answers that can change carry `Cache-Control: no-store`.

**Paging.** A page has `items` (or `changes`), `more` and, when there is more, `next`. Pass
`next` back as `after`. `limit` defaults to 200. A value outside 1 to 500 is clamped, not
refused.

**Errors.** An error answer is `{"error": "<one sentence>", "code": "<word>"}` with
`no-store`. The code is also in the `Fotela-Code` response header, for a client that can read
only the headers (Apple's background upload shows an app the headers of a finished upload, not
its status). The sentence is for people. The code is for programs: one lower-case word, with
words joined by `_`. Each status has a code of its own, and a status that covers cases a client
must tell apart has more specific codes as well. A code, once given, keeps its meaning; new codes
may be added within version 1, so a client treats a code it does not know as its status's own.
The 410 also says `start_over: true`. Answers the server makes identical on purpose stay
identical, code included: every 404, and every refused login.

This holds for errors axum would otherwise answer itself, too: a path no route has (404
`not_found`), a method the address does not take (405 `method_not_allowed`), and a query or path
parameter of the wrong type, such as `?limit=abc` (400 `bad_request`). Only answers with no body
have no code: `304`, the `416` of a byte range, and every answer to `HEAD`. Of these, an error
answer to `HEAD` still carries its `Fotela-Code` header; `304` and `416` have none.

| Status | Code | When |
|---|---|---|
| 400 | `bad_request` | A malformed body, an unknown key in a body, a wrong value; a Bearer token **and** the session cookie; two `Authorization: Bearer` headers |
| | `current_needed` | `current` is missing where it is needed: a password change from a browser or from a device that was not added with the password, and an administrator's change that gives power over the server away ("`current`" under [Accounts](#accounts)). Ask the person for their own current password and send it |
| | `hash_mismatch` | An upload's bytes do not match its `Fotela-Content-Hash` |
| 401 | `log_in` | A read with no token where one is needed; a bad, revoked or unknown token, on **every** route, `GET /api/v1` included. Log in again |
| | `wrong_login` | The device login refused the login name and password: wrong, unknown or disabled alike |
| 403 | `not_allowed` | The account's level is too low |
| | `wrong_current` | `current` is not the password of the account that asks, on every route that takes it. The account may make the change: ask for the password again. It counts as a failed login |
| | `not_from_page` | A change (`POST`, `PATCH`, `DELETE`, `OPTIONS`) with no token, except the device login and the upload preflight. To an app this means its token was not sent |
| | `wrong_host` | A `Host` that is not one of the server's names |
| | `fixed` | A change to a setting that whoever runs the server has fixed ([fixed settings](../architecture/fixed-settings.md)); asking again does not help. Of the routes here, only `POST /api/v1/invitations` with `own_library` (true when left out) |
| | `refused` | A sign-in wait: the phone said no, or picked another number than the browser's |
| | `sign_in_again` | A request that asks for the password again, or for `current` on the administrator's routes, from an account a [sign-in service](../architecture/outside-sign-in.md) signs in that has not signed in there again, in that browser, in the last 5 minutes. A device is always answered this: say that the change is made on fotela's page |
| | `wrong_number` | A sign-in approval with a number that is not the browser's; the request ends |
| 404 | `not_found` | Not found, **or** found but the account has no grant on its library. The two answers are the same, so that an account cannot learn what exists |
| 405 | `method_not_allowed` | A method the address does not take |
| 409 | `conflict` | A conflict on a route outside the promise |
| | `no_account` | The device login, when the server has no account yet |
| | `too_many_devices` | The device login, when the account already has 50 devices |
| | `no_address` | Asking for a code for a phone, when the server has no address a phone can reach |
| | `outside_account` | A password for an account that a [sign-in service](../architecture/outside-sign-in.md) signs in: changing one's own, setting or resetting another's, using a reset link. It has none here, and `POST /api/v1/devices` with a login and password answers 401 `wrong_login` for it. Its phones log in with a code |
| | `login_taken` | A login name an account already has (making an account, joining with an invitation) |
| | `upload_in_use` | Another request is receiving this upload right now; retry |
| | `upload_offset` | A `PATCH` at another offset than the upload's; `Upload-Offset` says the right one |
| | `upload_complete` | A `PATCH` to an upload that is complete |
| | `taken_over` | A newer request on the same upload took it over |
| 410 | `start_over` | A changes position that cannot be continued, or a search's cursor from before search moved to another model |
| 411 | `length_required` | An upload without `Content-Length` |
| 413 | `too_large` | An upload over 100 GiB |
| 415 | `not_json` | A route that takes JSON got another `Content-Type`. With a token this is checked before the account's level |
| 422 | `skipped` | An upload that is not a photo or video, or whose content was purged |
| 429 | `too_many_attempts` | Too many login attempts; `Retry-After` says how many seconds to wait |
| 500 | `server_error` | The server failed; the details are only in its log |
| 503 | `busy` | The server is busy (`Retry-After`): a full login queue (1 second) or 8 uploads already being received (30 seconds) |
| | `search_off` | Search cannot be used now: no search helper, no model, a model that failed its check, or a helper on another computer that cannot be reached or is not the paired one; `error` says which, and whether it is checked again |
| | `look_only` | Any change, while whoever runs the server lets nothing be changed ([look only](../architecture/operator-channel.md)); reading, logging in and `has` go on. It says nothing about the photo, so an upload answered this way has no `Fotela-Outcome`: keep the photo and try again after `Retry-After` (300 seconds) |
| | `storage_away` | An original (`/o/`) that is in a [storage](../architecture/encrypted-mode.md) which cannot be used now. It is not lost: try again later. Thumbnails go on |
| | `storage_behind` | An upload, while too many originals wait to be moved to that storage. It says nothing about the photo, so it has no `Fotela-Outcome`: keep the photo and try again after `Retry-After` |
| 507 | `no_space` | Not enough disk space for an upload |

## Logging in as a device

A device trades a password, or a one-time code read from a signed-in browser, for a token once,
then sends the token on every request.

| Route | Needs | Body | Answer |
|---|---|---|---|
| `POST /api/v1/devices` | nothing | `{"login", "password", "name"}` or `{"code", "name"}` | 201 `{"token", "device_id", "account": {"account_id", "login", "name", "role"}}` |
| `POST /api/v1/devices/code` | session | `{}` | 201 `{"code", "origin", "ends"}`; 409 `no_address` |
| `POST /api/v1/devices/code/cancel` | session | `{}` | 204, whether or not there was a code |
| `GET /api/v1/session` | nothing | | `{"account"?, "no_login", "setup", "look_only"?, "storage_away"?, "sign_in"?, "confirmed_s"?}`: who the token belongs to; no `account` when nobody is logged in; `look_only` is `true` while nothing can be changed; `storage_away` is `true` while originals that are only in a storage cannot be opened; `sign_in` is `{"name"}`, the [sign-in service](../architecture/outside-sign-in.md) of the page's login form, where there is one; `confirmed_s` is for the page only. An `account`, here and in the account views, has `outside: true` when that service signs the person in |
| `GET /api/v1/devices` | session | | `{"devices": [{"device_id", "name", "created", "last_used"?, "by"?}]}`, the account's own devices |
| `DELETE /api/v1/devices/{device_id}` | session | empty, **with** `Content-Type: application/json` | 204. A device deleting itself with its own token is how an app logs out |

- `name` is 1 to 64 characters after trimming. A wrong name is 400, does not count as a
  password guess and does not use a code up. A body with keys of both kinds is 400.
- One answer covers a wrong password, an unknown login and an account that is disabled, past
  its end or removed: 401. Logins are
  throttled per address and login (429), and at most 32 wait for a hashing permit (503).
- 409 when the server has no account, and 409 when the account already has 50 devices. The
  oldest device is never pushed out.
- The token is `fd1_` and 64 lowercase hex characters. It appears only in this one answer. The
  server stores only its hash.
- A token does not expire. It stops working when it is revoked, when its account is disabled,
  removed or reaches its end, or when the account's password is changed or reset. Then every
  request answers 401, and the app must log in again.
- A token has the permissions of its account. "Session" in the tables below means a cookie or
  a token.
- `by` says how a device was added when not with the password. `code` is a one-time code. More
  words may be added. A device with any `by` needs `current` to set a new password
  ([Accounts](#accounts)), and one without it does not. An app finds its own entry by the
  `device_id` it was given.
- The JSON body of the device login is part of its defence against other websites. A browser
  cannot send it cross-site without a preflight, and the server never agrees to one. Do not ask
  for it to accept a form body.
- `POST /api/v1/session` (the cookie login) and `DELETE /api/v1/session` (its logout) are for
  the page only. They take changes only from the page's own origin, so an app cannot use them.

**Adding a phone with a code.** A person signed in on the page gets a code, and the phone that
reads it is logged in as that account with nothing typed.

- The code is `pc1_` and 64 lowercase hex characters. It is only in the answer that makes it.
  `ends` is a time, 5 minutes away. An account has one live code: making another ends the first.
- The link in the QR code is `fotela://phone#o=<origin>&c=<code>`. `origin` is the address the
  phone uses for the server. It is the page's own, unless the page is open at a loopback address
  (or an app asks). Then it is the first https address the server was told it is reached by, else
  the first of any kind, never a loopback one and never the share address. With none, the answer
  is 409 `no_address` and there is no code.
- A code works once, and any use ends it, a login refused with `too_many_devices` included. A code
  that is unknown, used, cancelled or ended is 404, `this code does not work`. So is one whose
  account changed its password or was disabled since. No device is added.
- Codes that do not work count against the address (429, `Retry-After`), apart from passwords.
- A restart of the server forgets every code.
- With no account, and under `--no-login` without a session, asking for a code is 400.

How: [listening and devices](../architecture/listening-and-devices.md) §28.2 to §28.4 and §28.11,
[accounts](../architecture/accounts.md).

## Signing in with a phone

A browser shows a code, and a phone that is signed in approves it, so the person types no password
in the browser. The browser starts a request and waits; the phone looks the code up and picks the
number the browser shows; on approval the waiting browser has a session at once.

| Route | Needs | Body | Answer |
|---|---|---|---|
| `POST /api/v1/sign-in` | nothing | `{}` | 201 `{"code", "secret", "number", "ends"}` |
| `POST /api/v1/sign-in/wait` | nothing | `{"secret"}` | 200 `{"account"}` with the session cookie once approved; 202 `{"state": "waiting"}` while nothing happened; 403 `refused` |
| `POST /api/v1/sign-in/cancel` | nothing | `{"secret"}` | 204, always |
| `POST /api/v1/sign-in/look` | session | `{"code"}` | 200 `{"browser", "address", "started", "choices": [n, n, n]}` |
| `POST /api/v1/sign-in/approve` | session | `{"code", "answer": "yes", "number"}` or `{"code", "answer": "no"}` | 204; 403 `wrong_number` |

- The code is `si1_` and 64 lowercase hex characters, the secret 64 hex characters, `number` an
  integer from 10 to 99, and `ends` a time. The browser alone keeps the secret and the number; only
  the start answers them. The code is not enough to get a session: `wait` takes the secret.
- The page shows the code as a link, `fotela://sign-in#o=<origin>&c=<code>`, for a QR code. `o` is
  the address of the server the browser is on and `c` the code.
- Number matching: `look` offers three different numbers, one of them the browser's. The person
  picks the one the browser shows. The right number approves. A wrong one answers 403
  `wrong_number` and ends the request, so a later right number finds none (404) and the waiting
  browser gets 403 `refused`. `"answer": "no"` refuses the same way.
- `wait` is held for up to 25 seconds and answers 202 while nothing happened; ask again. It
  answers at once when the phone answers. The session is given once.
- A request ends after 5 minutes or after one use. A code or secret that is unknown, used or
  ended is the same 404, `this sign-in does not work`. An account that is disabled, removed or
  past its end cannot approve (401), and a session is not made for it.
- Starts and unknown codes count against the address like wrong passwords (429, `Retry-After`),
  starts apart: many starts slow further starts, not the wait or the phone's answer of the
  last one. A session given by `wait` forgives both. At most 5 requests wait per address and 200 in all;
  the oldest goes first. Nothing is written: a restart forgets every request.

How: [accounts](../architecture/accounts.md) 27.11.

## Uploading

Uploading is for backup. Each file is one request, and its body is the file's bytes. The
outcome is in the response headers as well as the body, because Apple's background upload lets
the app read only the headers, and only from iOS 26.4. An upload can be resumed with the IETF
resumable upload draft.

| Route | Needs | Answer |
|---|---|---|
| `POST /api/v1/libraries/{slug}/has` | writer | `{"hashes": [...]}` (1 to 1000 content hashes) in; `{"missing": [...], "purged": [...], "trashed": [...], "found": {"<hash>": "<asset_id>"}}` out |
| `OPTIONS /api/v1/libraries/{slug}/uploads` | nothing | 200 with `Upload-Limit: 107374182400` (a bare number, as Apple's article writes it) |
| `POST /api/v1/libraries/{slug}/uploads` | writer | See below |
| `HEAD` or `GET /api/v1/uploads/{id}` | the account that created it | 204 with `Upload-Offset`, `Upload-Complete`, and `Upload-Length` when known |
| `PATCH /api/v1/uploads/{id}` | the same | Continues from `Upload-Offset` |
| `DELETE /api/v1/uploads/{id}` | the same | 204 |

**Ask first.** Send the content hashes to `has` and upload only what is `missing`. Never
upload what is `purged`: a person deleted it for good, and the server refuses it (422). What is
`trashed` comes back out of the trash when it is uploaded again. What the library has is in
`found`, each hash with the asset that holds it, the one an upload of it would name in
`Fotela-Asset`: a phone that finds its photo already there learns which asset it is without
sending it.

**Request headers.**

- `Fotela-Name` (required): the original file name, percent-encoded UTF-8. It is 1 to 255
  bytes after decoding, with no `/`, `\` or control character. It never becomes a path.
- `Content-Length` (required). Chunked transfer gets 411.
- `Fotela-Content-Hash` (optional): the file's BLAKE3 hash. If it is already in the library,
  the server reads the body to the end, throws it away, and answers 200 `duplicate`. If the
  bytes do not match it, the answer is 400 `hash-mismatch` and the upload is thrown away.
- `Upload-Complete: ?1` or `?0` (or Apple's older `Upload-Incomplete`). A request with neither
  counts as complete. Only a request that carries one of these, or
  `Upload-Draft-Interop-Version`, gets a `104 (Upload Resumption Supported)` with `Location`
  before the final answer.
- A Live Photo: give both halves the same `Fotela-Group` and `Fotela-Parts: 2`. The first half
  to finish answers `held`. The two are imported as one asset when the second arrives. A half
  whose partner does not arrive within 24 hours is imported alone. A half whose answer was lost
  may be sent again with the same `Fotela-Group`: it answers `held` again.

**The final answer.** Response headers: `Location` (the upload's absolute address),
`Upload-Offset`, `Fotela-Outcome` and, when there is an asset, `Fotela-Asset` and, on an answer
of 400 or more, `Fotela-Code`. The JSON body is
`{"outcome", "asset_id"?, "location"?, "offset"?}`; an answer of 400 or more also has `error` and
`code`, like every error. An early `duplicate` has only `outcome` and `asset_id`, because no
upload was made.

| `outcome` | Status | `Fotela-Outcome` | Meaning |
|---|---|---|---|
| `imported` | 201 (`POST`), 200 (`PATCH`) | yes | A new asset; `Fotela-Asset` names it |
| `duplicate` | 201, 200, or 200 early with a declared hash | yes | Already there; `Fotela-Asset` names it |
| `held` | 201, 200 | yes | Half of a Live Photo, waiting for the other half |
| `skipped` | 422 | yes | Not a picture or video, or purged content; `error` says which |
| `hash-mismatch` | 400 | no | The bytes did not match `Fotela-Content-Hash` |
| `taken-over` | 409 | no | A newer request on the same upload took it over |
| `failed` | 500 | no | The import failed; the details are only in the server's log |

A part that is not the last one (`Upload-Complete: ?0`) answers 201 (`POST`) or 204
(`PATCH`) with `Location` and `Upload-Offset` and no body.

**Resuming.** After a cut, `HEAD` the upload's `Location` to learn the offset, then `PATCH`
from it. The server reports only an offset it has written to disk. A `PATCH` at the wrong
offset is 409 with the right one in `Upload-Offset`. Going past the declared length is 400.
An upload that has not moved for 7 days is deleted, and `HEAD` then answers 404: start again.

**Limits.** A file is at most 100 GiB. At most 8 bodies are received at once (`PATCH`
included); one more gets 503 with `Retry-After: 30`. Not enough free disk space is 507.

An upload that another account created is always 404, an administrator's included.

How: [uploads](../architecture/uploads.md).

## Reading the library

| Route | Needs | Answer |
|---|---|---|
| `GET /api/v1/libraries` | session | `{"libraries": [{"library_id", "slug", "name", "level", "uploads", "dated", "undated", "trashed"}]}`. `level` is `reader`, `writer` or `owner`. `uploads` says whether the library takes uploads (an external library never does). `trashed` counts what this account's trash lists: for a writer or owner, guests' files left out included; for a reader, not |
| `GET /api/v1/libraries/{slug}/timeline?undated=1&after=&limit=` | reader | A page of items, newest first. Dated and undated assets are two separate timelines |
| `GET /api/v1/libraries/{slug}/months` | reader | `{"months": [{"month": "YYYY-MM", "count"}]}`, newest first; the counts add up to `dated` |
| `GET /api/v1/libraries/{slug}/months/{month}?after=&limit=` | reader | A page of one month, `{month}` written `YYYY-MM`. A bad month is 400; an empty month is an empty page |
| `GET /api/v1/libraries/{slug}/assets?<filter>&after=&limit=` | reader | A page of one collection. The filter is exactly one of `album=<id>`, `tag=<name>`, `person=<person_id>`, `favorite=1`, `undated=1`. `person` lists the assets with a face of that person, named by someone or (since 2027-01-01) matched by the server; a merged person's id lists the person it was merged into. Order: dated by capture time, newest first, then undated. Each item of `person` has `person_faces`, `[{"box", "named"}]`: their faces on it, `named` false for a match. To say a photo is not theirs, send those boxes in `face.reject` (after `face.clear` a face would match again); to take that back, `face.assign` for a named face and `face.clear` for a match. With `person`, `order=unsure` gives the matches the server is least sure of first and those somebody named last; any other `order`, or one with another filter or on `…/ids`, is 400 (both added 2027-01-01; an older server ignores `order`) |
| `GET /api/v1/libraries/{slug}/assets/ids?<filter>` | reader | `{"ids": [...]}`, every id of the collection, for "select all" |
| `GET /api/v1/libraries/{slug}/albums` | reader | `{"albums": [{"album_id", "title", "count", "cover"?, "shared", "people", "groups", "changed"?}]}` |
| `GET /api/v1/libraries/{slug}/tags` | reader | `{"tags": [{"name", "count"}]}` |
| `GET /api/v1/libraries/{slug}/faces` | reader | `{"enabled", "model", "models": [{"name", "available", "personal_use_only"?, "reason"?}], "progress": {"done", "total", "running"}, "waiting"?: {"reason", "since"?}, "counts": {"people", "suggestions", "groups", "few", "skipped", "unmatched"}}`: whether faces are on, the model chosen, how far finding them has come (`running` is true until every photo is looked at and the questions are made from every face found), `waiting` why photos wait, while photos are left that no photo worker can be sent, and since when, unless it is that no worker has the model (only on a server with photo workers; added 2026-12-24), and how many questions wait, the same `counts` as the queue's (`suggestions` is always 0 since 2027-01-01, `few` the groups of a few photos, `groups` the others, `skipped` the questions about skipped faces) |
| `GET /api/v1/libraries/{slug}/people` | reader | `{"people": [{"person_id", "name", "faces", "cover"?, "member"?}], "more": false}`, the most faces first; `cover` is a face, `{"asset", "box"}`; `member` is present for a person linked to a family member (`person.link`, `person.unlink`) and is `{"member_id", "name", "has_account", "relation"?, "gender"?}`, whoever reads the library (`relation` is what the member is to the asker's own member, absent with none; `gender` is `"female"` or `"male"`, absent when not said). `person.link` naming a member that does not exist is 400 `no such member`; `person.rename` of a person linked to a member who keeps their name (`rename_self`) is 403 unless the sender is that member's account or an administrator (naming faces is not restricted) |
| `GET /api/v1/libraries/{slug}/faces/queue?limit=` | reader | `{"suggestions": [{"person_id", "name", "faces": [{"asset", "box", "similarity", "alike": [{"asset", "box"}]}]}], "groups": [{"group_id", "faces", "size"}], "few": [...], "skipped": {"suggestions": [...], "groups": [...]}, "unmatched": [{"person_id", "verdict", "asset", "box"}], "counts", "more", "current"}`: the questions to ask a person next. `suggestions` is always empty since 2027-01-01: a face that matches a person is theirs, and is taken out on their page when it is wrong. Those in `skipped` come person by person, the person with the most faces named first, each person's most similar face first; `alike` are faces near-identical to it, on other photos, that one answer may answer with it (send them in the same `face.assign`, `face.reject` or `face.ignore`); `groups` are the groups of 5 photos or more, largest first, and `few` the smaller ones, in the same shape, each list at most `limit` long; `skipped` holds the questions about faces skipped (`face.skip`), in the same shapes: a suggestion whose face asked about is skipped, and the skipped faces of a group as a group; `counts` are of the whole lists, as in `GET …/faces`, and `more` says one was cut. A face decided since the latest proposal leaves the lists and the counts at once. `current` is false while the server has not yet made its questions again from every answer recorded: what an answer implies (a "no" rules out faces like the one rejected) shows once it is true, within a moment; read again until it is |
| `GET /api/v1/libraries/{slug}/search?q=&from=&to=&person=&album=&tag=&favorite=&after=&size=&limit=` | reader | `{"items", "more", "next"?, "searched", "waiting", "likely"}`: the photos the filters allow (as `GET …/assets` filters them, `from` and `to` days `YYYY-MM-DD` in the photo's own time, `favorite=1`), the nearest to the description `q` first; items as in the timeline, no score; `size` a page (50, at most 200), `limit` the whole search (200, at most 1,000); `searched` the photos ranked, `waiting` those with no vector yet, `likely` how many of the whole search's photos, the first, are likely matches (the same on every page; added 2026-12-18, so an older server leaves it out and every photo counts as likely): a client shows those, then the rest only when asked. `next` names the model it ranked under: after search moved to another model (an administrator switched it), it is 410 `start_over` and the search begins again. 400 for an empty `q`, one over the characters `GET …/search/state` gives (`max_characters`, 1,000 at most), a malformed day or cursor; 404 for an album or person the library does not have; 503 `search_off` with why while search cannot be used (no helper, no model, a model that failed its check, a remote helper unreachable or not paired). The text is never logged (feature `search`) |
| `GET /api/v1/libraries/{slug}/search/state` | reader | `{"ready", "reason"?, "checking"?, "model", "speed", "max_characters", "progress": {"done", "total", "passed_over", "running", "seconds_left"?}, "waiting"?: {"reason", "since"?}, "switch"?: {"model", "identity"?, "why", "held"?, "progress"?, "waiting"?: {"reason", "since"?}}}`: whether search can be used and why not, `checking` (true) while its model is being checked or is about to be, the answer changing without anyone asking, the model chosen, the indexing speed (`paused`, `low`, `normal`, `full`), the longest search text taken in characters (`max_characters`: 1,000, or 100 while a helper shared by several households answers; added 2026-12-23, an older server leaves it out and takes 1,000), and the library's photos with a vector, of those a search can find; `passed_over` are those no picture could be made of; `seconds_left` an estimate while running; `waiting` as for faces; `switch` while the model is being switched: the model switched to and the library's photos with its vector (searches are answered with the model before until every photo has one), with `waiting` as beside it but for the photos left under that model (added 2026-12-24), or `held` with why the switch waits; `why` is `chosen` (an administrator chose another model) or `upgrade` (an upgrade of fotela or of its search helper: "Search is being updated") |
| `GET /api/v1/libraries/{slug}/trash?after=&limit=` | reader | A page of items, each with `trashed_at` and `kept_until` |
| `GET /api/v1/assets/{asset_id}` | reader or shown | One asset in full (below) |
| `GET /api/v1/shared` | session | `{"albums": [{"album_id", "title", "count", "cover"?, "new"}], "libraries": [{"slug", "name", "level", "new"}]}`: the albums of any library that are shown to this account, and the libraries given to it (by a grant of its own or its groups', not those it left). `new` says it became shown or given after `POST /api/v1/shared/seen` was last sent (never sent: all). Both lists are empty for an administrator, and when the server has no accounts |
| `POST /api/v1/shared/seen` | session | `{}` → `{}`: this account has looked at what is shared with it; what is shared after this is `new`. 400 with no login |
| `GET /api/v1/groups` | session | `{"groups": [{"group_id", "name", "members": [{"account_id", "name"}]}]}`, by name; never a login |
| `GET /api/v1/libraries/{slug}/access` | owner | `{"accounts": [{"account_id", "name", "level"}], "groups": [{"group_id", "name", "level"}]}`: who has access by a grant of their own; no logins |
| `POST /api/v1/libraries/{slug}/access` | owner | `{"account_id" or "group_id", "level": "reader" or "writer" or null}`: give or (with `null`) take away; answers the access list as above. 403 for `owner` and for an owner's access; 400 for an account that is disabled, ended or removed, or a group that does not exist |
| `POST /api/v1/libraries/{slug}/leave` | reader | `{}` → `{}`: the account stops being given the library. 409 for an owner; 404 when it is not shared with it; 400 for an administrator, who has every library |
| `POST /api/v1/albums/{album_id}/leave` | reader or shown | `{}` → `{}`: the account stops being shown the album, until it is shown it again (`album.leave` is sent only by this route, never through `…/ops`). 400 for an administrator |
| `POST /api/v1/albums/{album_id}/collect` | writer | `{"ends"?, "review"?, "guests_see"?}` → 201 `{"link": {…}, "token": "fc1_…"}`: a collect link, through which people with no account add files to the album. `ends` is a time such as `2027-01-31T00:00:00Z`, `null` for never, or absent for 30 days; `review` defaults to true (a guest's files wait for a writer), `guests_see` to false. 409 when the album has a link that is not removed; 400 for an end that is not in the future. The link is `{"link_id", "album_id", "ends"?, "on", "review", "guests_see", "changed", "files"}` (`ends` absent for a link that never ends), never with the token. The page builds the address `<origin>/c#<token>`, `<origin>` being `share_origin` when the answer has it and the page's own origin otherwise; the token and `share_origin` are answered only here and by the next route, with `Cache-Control: no-store`, and the token is in no journal record. `share_origin` is the name the server was given with `--share-origin` (the address guests come in at, when `--share-listen` is given) and is absent when there is none |
| `GET /api/v1/albums/{album_id}/collect` | writer | `{"link": {…}, "token", "share_origin"?}` while the link is not removed (`share_origin` as above); 404 when there is none |
| `POST /api/v1/albums/{album_id}/collect/{link_id}` | writer | `{"ends"?, "on"?, "review"?, "guests_see"?}` → `{"link": {…}}`: what is given replaces what was. 404 for a link that is not this album's or was removed |
| `POST /api/v1/albums/{album_id}/collect/{link_id}/remove` | writer | `{}` → `{}`: the link never works again and its token is forgotten. 404 as above |
| `GET /api/v1/albums/{album_id}/waiting` | writer | `{"assets": [{"id", "version", "guest_name", "added"}]}`: the guests' files that wait for a writer, oldest first; their thumbnails are read from `/t/…` |
| `POST /api/v1/albums/{album_id}/waiting/let-in` | writer | `{"assets": [ids]}` → `{"assets": [ids]}`: the files are let in and put in the album. 400 for an id that is not waiting in this album |
| `POST /api/v1/albums/{album_id}/waiting/leave-out` | writer | `{"assets": [ids]}` → `{"assets": [ids]}`: the files go to the trash; restoring one makes it wait again. 400 as above |
| `POST /api/admin/groups` | administrator | `{"name", "members": [account ids]}` → `{"group": {…}}`; 409 for a name in use |
| `POST /api/admin/groups/{group_id}` | administrator | `{"name"?, "members"?}` → `{"group": {…}}` |
| `POST /api/admin/groups/{group_id}/remove` | administrator | `{}` → `{}`; what the group was given goes with it |
| `GET /api/v1/family` | session | `{"me"?: member id, absent when the account has no member, "members": [{"member_id", "name", "has_account", "account_id"?, "gender"?, "memorial", "rename_self", "has_picture", "relation"?}], "relations": [{"kind", "a", "b"}]}`: the members this account reads (an administrator: all; otherwise its own member, everyone joined to it by `parent`, `partner`, `sibling` and `relative` facts at any distance, its direct friends, and the members linked to persons of the libraries it can read) and the facts whose two ends are both read. `relation` is what the member is to `me`: `parent`, `child`, `partner`, `sibling`, `grandparent`, `grandchild`, `parent_in_law`, `child_in_law`, `sibling_in_law`, `aunt_uncle`, `niece_nephew`, `cousin`, `relative` or `friend`, absent when none; the client chooses the words with `gender`. A member with an account has the account's name. `account_id` is the account the member is, present while that account exists and is not removed. `rename_self` says only the member's own account may rename the persons linked to it; `has_picture` says a picture is chosen (its route may still answer 404 when that face is no longer assigned to a person linked to the member). Never a login |
| `POST /api/v1/family/members` | session | `{"name", "gender"?: "female" or "male" or null}` → `{"member": {…}}`: a member without an account. 400 for a bad name or gender |
| `POST /api/v1/family/members/{member_id}` | session | `{"name"?, "gender"?, "memorial"?, "rename_self"?, "picture"?}` → `{"member": {…}}`; `picture` is `{"library_id", "asset_id", "box"}` or `null`. 404 for a member this account cannot read; 403 for one that is not its own and has an account or no fact with its own member; 409 for a name given to a member with an account (the account's name is the account's); 400 for a bad value |
| `POST /api/v1/family/members/{member_id}/remove` | session | `{}` → `{}`: a member without an account, and the facts that name it. 404, 403 as above; 409 for a member with an account |
| `POST /api/v1/family/relations` | session | `{"kind": "parent" or "partner" or "sibling" or "friend" or "relative", "a", "b", "remove"?: bool}` → the family as `GET /api/v1/family` answers it. `a` is the parent for `parent`; either end may be `"me"`, this account's own member, made first when it has none. 403 when neither end is the account's own member and an end has an account or is not joined to it; 404 for a member that does not exist; 400 for a member related to themselves, for a member their own ancestor, for another kind, or for `"me"` without a login. A fact already there, or taken back when it is not there, is answered 200 and nothing is written |
| `POST /api/v1/family/me` | session | `{}` → the family as `GET /api/v1/family` answers it, with `me`: makes the account's own member when it has none, and writes nothing when it has one. 400 without a login |
| `GET /api/v1/members/{member_id}/picture` | session | `?size=` 96 to 320, default 160 → a square JPEG, `Cache-Control: private, no-store`: the face the member shows as their picture, cut as `/t/{asset_id}/face` cuts one. 404 unless this account reads the member and the member has a picture whose face is still assigned to a person linked to them; it reaches nothing else of that photo or library, which an account without a grant on the library still answers 404 |
| `GET /api/v1/people` | session | `{"people": [{"account_id", "name"}]}`: every other account that can be used (not disabled, past its end or removed), for choosing whom to show an album to |
| `GET /api/v1/albums/{album_id}` | reader or shown | One album, as in the library's album list, with `groups` (`[{"group_id", "name"}]`) beside `people`. An account it is only shown to gets no `shared`, `people`, `groups` or `changed` |
| `GET /api/v1/albums/{album_id}/assets?after=&limit=` | reader or shown | A page of one album |
| `GET /api/v1/albums/{album_id}/archive` | reader or shown | The whole album as a streamed ZIP, with no length |

"Shown" means an account with no grant on the library, but with an album of it shown to them.
That account sees only the shown albums and their assets, with `favorite` always false,
`tags` empty and no `rating`.

**A timeline item** has `id`, `mime`, `thumb`, `version`, and when known `captured`, `name`,
`duration_ms` (video), `aspect` (width ÷ height as shown upright, 4 decimals), `live_video`
and `favorite`. `thumb: false` means no thumbnail can be made of this type: do not ask `/t/`.

**An asset in full** has every field of a timeline item and also `sort_ts`, `imported_at`,
`albums` (album ids), `tags`, `favorite` (always present here), `files` (`role`, `mime`, `size`,
`content_hash`, `name`), and when known `captured_offset_min`, `width`, `height`,
`orientation`, `gps` (`lat`, `lon`), `place` (below), `camera_make`, `camera_model`, `lens_model`,
`focal_length_mm` (the lens's own, not the 35 mm equivalent), `focal_length_35mm` (the 35 mm
equivalent the file states, whole millimetres: 26 for an iPhone's 4.25 mm), `f_number`,
`exposure_time` (a string of seconds: `"1/500"`, `"2"`, `"13/10"`), `iso`, `exposure_bias_ev`,
`title`, `description`, `rating` (an integer from 1 to 5, set with `field.set` and taken back
with `field.clear`), `trashed_at` and `copy` (a full-size JPEG copy can be made, see below). An
asset that was merged into another answers as the one it was merged into. When its library has faces on, and the
account is not one the asset is only shown to, it has `faces`: `[{"box", "person_id"?, "name"?,
"state", "matched"?}]`, `state` being `assigned`, `suggested` or `unknown`. A `suggested` face with
`matched: true` (added 2027-01-01) is the person's without a question: show it as a named one, and
offer "Not {name}" (`face.reject`) to who may write. An app that does not know the field asks
"Is this …?", and its answer counts. A face nobody decided about that
is too small or too uncertain to ask about (someone far away in the background, say) is not
listed.

**`place`** (added 2026-12-30, so an older server leaves it out) is where the photo was taken, in words:
`{"near"?, "landmark"?, "town"?, "region"?, "country"?}`, each
`{"name", "en"?, "zh"?}`, `name` being the local name. It is there only when an administrator
turned place names on, the server has looked this position up and something has a name there, so it
is often absent where `gps` is present. It is given to exactly those who are given `gps`. Show each
part in the app's language where there is a field for it (today only `zh`), else in English (`en`),
else the local `name`, from the town out, and label it "Place". The server leaves out a part that is
called as one before it in English (or locally, without an English name); in another language, leave
out a repeat yourself. `near` and `landmark` (added 2027-01-01) are there only when an administrator
turned landmarks on too. `landmark` is a park, a building or another named place the photo was taken
in or right beside. `near` is the nearest sight within 30 m: show it with the word "near" ("near Albert
Memorial, Hyde Park, London, England, United Kingdom"). Either can be there without the other, and
neither replaces `town`. An app that does not know them shows the rest as before. No feature word announces it. A photo comes again in the
[changes feed](#following-changes) when its names come, change or go.

**A face** is `{"asset", "box": [x, y, w, h]}`, the box in whole units of 1/10000 of the picture
as shown upright, as in the journal. A face route answers 404 to an account the library's
albums are only shown to.

**Pictures and bytes.**

| Route | Needs | Answer |
|---|---|---|
| `GET /t/{asset_id}/{edge}?v=<version>` | reader or shown | A JPEG thumbnail; `{edge}` is the long edge in pixels, 256 or 1440 (any other number is 404). With `v` equal to the item's `version` it is cached as immutable; without it, `no-cache` with an `ETag`. `?trash=1` asks for an asset in the trash, and only such an asset |
| `GET /o/{asset_id}[?role=live_video]` | reader or shown | The original bytes, as stored. One byte range (`bytes=a-b`, `a-`, `-n`); `ETag` is the content hash; `private, no-cache` |
| `GET /api/v1/assets/{asset_id}/jpeg` | reader or shown | A full-size upright JPEG copy of a HEIC or DNG, made on request and never stored. 404 when `copy` is absent |
| `GET /t/{asset_id}/face?box=x,y,w,h&size=&v=` | reader | A square JPEG of one face, cut from the 1440 thumbnail with a margin; `size` 96 to 320 (160 when left out). Cached as `/t/` is |

`version` changes when the original, its orientation or the way thumbnails are made changes,
and never otherwise. An address with the current `version` can be kept forever.

How: [the server](../architecture/serve.md), [the version 1 interface](../architecture/app-interface.md) §31.4 and §31.5.

## Following changes

`GET /api/v1/libraries/{slug}/changes?after=&limit=` (reader) is how a client keeps a local
copy current. It gives **states**, not journal records: "this asset now looks like this", or
"this is gone". Imports write no journal record, so the journal alone would miss every upload.
An asset also comes again when the names of its `place` come, change or go.

- A page is `{"changes": [...], "more", "next"}`. Each item is
  `{"kind": "asset", "id", "asset": <an asset in full>}`,
  `{"kind": "album", "id", "album": {"id", "title"}}`, or `{"kind", "id", "gone": true}`.
- Without `after`, the feed lists everything from the start and skips what is gone. Keep the
  last `next`. Asking with it later gives every change after it, with no gap.
- A position is opaque. It survives a server restart.
- **410 with `start_over: true`**: the position cannot be continued. This happens after an
  index rebuild, a merge, an index restored from an older copy, or a change in how thumbnails
  are made or which decoders work. Drop the position and read from the start. Nothing is lost.
- One answer is read in one transaction, so a page is consistent even while the server writes.
- An unknown kind of change may appear in a later version. Skip it.

How: [the version 1 interface](../architecture/app-interface.md) §31.1 to §31.4.

## The server, for an administrator

| Route | Needs | Answer |
|---|---|---|
| `GET /api/v1/server` | administrator | The server's version, how long it has run, the machine's and its own use of it, and each library's counts |

```json
{ "version": "0.1.0", "uptime_seconds": 1234,
  "resources": {
    "cpu_cores": 10, "load_average": [1.2, 0.9, 0.7], "process_cpu_percent": 3.5,
    "memory_total": 34359738368, "memory_available": 12345678901, "process_memory": 123456789,
    "disk_total": 1000000000000, "disk_available": 400000000000,
    "originals_bytes": 123, "thumbnails_bytes": 456, "index_bytes": 789 },
  "libraries": [{ "slug": "family", "library_id": "…", "name": "Family", "assets": 918,
                  "trashed": 2, "blobs": 920, "bytes": 123, "albums": 4, "journal_seq": 61 }] }
```

- A member's token gets 403 (`not_allowed`), like a member's session. Under `--no-login`, or
  with no account yet, it answers whoever reaches the server, as every route does.
- Every key is always there. Sizes and counts are whole numbers of bytes.
- `load_average` is over 1, 5 and 15 minutes. It is `null` on Windows, which has none.
- `process_cpu_percent` is fotela's share of **all** the cores, 0 to 100, over the last few
  seconds (the server samples every 5 s). It is `null` in the first seconds after the server
  starts. 100 would be every core busy; one busy core on a 10-core machine is 10.
- `memory_*` are the machine's; `process_memory` is fotela's resident memory, `null` if it
  cannot be read.
- `disk_*` are of the file system that holds the data directory. Both are 0 if it cannot be read.
- `originals_bytes` is the originals in the data directory. An external library's files are in
  its own `bytes`, not here. `thumbnails_bytes` is every cache file made from the originals
  (thumbnails, and faces where they are on), and `index_bytes` the index. Both are measured at
  most every 10 minutes and are `null` until the first measurement ends, a few seconds after
  the server starts.
- Whoever runs the server can hide the computer from its administrators
  ([fixed settings](../architecture/fixed-settings.md)). Then `cpu_cores`, `memory_total`, `memory_available`,
  `disk_total` and `disk_available` are 0, and `load_average`, `process_cpu_percent` and
  `process_memory` are `null`. `cpu_cores` is never 0 otherwise: show the three sizes fotela keeps instead.
- `libraries` is the same list as the page's Administration › Libraries. No answer holds a path,
  a password, a hash or a token.

How: [serve](../architecture/serve.md), "The server's resources".

## Accounts

An administrator manages the accounts; every account changes its own name and password.

| Route | Needs | Body | Answer |
|---|---|---|---|
| `GET /api/v1/accounts` | administrator | | `{"accounts": [account, ...]}`, every account, removed ones included, in the order they were made |
| `POST /api/v1/accounts` | administrator | `{"login", "name", "role", "password", "current"?}` | 201 `{"account": account}`. Needs `current` when `role` is `administrator` |
| `POST /api/v1/accounts/{account_id}` | administrator | any of `{"name", "role", "disabled", "password", "grants", "ends", "current"}` | 200 `{"account": account}`. `{}` changes nothing. Needs `current` with `password`, and with `role` `administrator` for an account that is not one now |
| `POST /api/v1/accounts/{account_id}/remove` | administrator | `{"new_owners"?: [{"library", "account_id"}]}` | 200 `{"account": account}`, with `removed: true` |
| `GET /api/v1/accounts/{account_id}/devices` | administrator | | `{"devices": [...]}`, that account's devices as `GET /api/v1/devices` answers one's own; 404 for an unknown account |
| `POST /api/v1/accounts/{account_id}/devices/{device_id}/remove` | administrator | `{}` | 204, the device's token stops; 404 for a device that is not that account's |
| `POST /api/v1/account/name` | session | `{"name"}` | 200 `{"account": account}`, the account that asked |
| `POST /api/v1/account/password` | session | `{"current"?, "new"}` | 204. `current` may be left out only by a device that logged in with the password; without it a browser, or a device with a `by`, gets 400 `current_needed`. A wrong `current` is 403 `wrong_current`, and too many of them 429 `too_many_attempts`. With `current` from a browser, every other session and every device token of the account stop; from a device, every session and every other device token stop, and the device that asked keeps its token |

**An account** is `{"account_id", "login", "name", "role", "disabled", "removed", "no_password"?,
"ends"?, "created", "grants": [{"library", "level"}]}`. `role` is `administrator` or `member`, `level`
is `reader`, `writer` or `owner`, and `library` is a slug. No answer holds a password or a hash.
`no_password` is there, and `true`, only while nobody can log in to the account because it never had one.

- **`current`** on the administrator's routes is the password of the administrator who asks, not
  of the account that is changed (that one's new password is `password`). It is needed from a
  session and from every device, however the device was added, to set any account's password
  (one's own included), to make an administrator, to invite one and to make a reset link. Without
  it the answer is 400 `current_needed`; with a wrong one 403 `wrong_current`; after too many
  wrong ones 429 `too_many_attempts` with `Retry-After`, counted with the logins of that address
  and login name. Nothing is changed by any of them. The role is read again as the change is
  written, so 400 `current_needed` can also answer a role that needed none when it was sent.
  Sent where it is not needed, `current` is not checked (400 only if it is not a string). A server
  with no account, or run with `--no-login`, never asks for it.
- An administrator with `outside` has no password to send. From a device these changes answer 403
  `sign_in_again` whatever `current` says: say that they are made on fotela's page, after signing
  in again there.
- `grants` replaces the whole list. A `password` set by the administrator stops the account's
  sessions and tokens, as `disabled: true` does.
- `ends` is a time in UTC written `2027-01-31T00:00:00Z`, or `null` to take the end away. From
  that time the account is treated as disabled: its sessions and tokens answer 401 on their
  next request and it cannot log in. An end at or before now stops them at once. Moving an end
  that has passed into the future, or taking it away, lets the account log in again, but its
  sessions and tokens from before stay stopped. Anything else is 400.
- A removed account stays in the list with its id, its name and when it was made. Its login is
  replaced, so the old login can be given to a new account, which gets a new id. Its grants,
  sessions and tokens are gone. A removed account cannot be changed or removed again
  (409).
- An account that is the only owner of a library cannot be removed until `new_owners` names
  another account, one that can be used, to own each such library: 409 names the library, 400
  for a new owner who is not such an account or a library that does not exist.
- 409 for a change or removal that would leave no administrator who can be used and has no
  end, so the only administrator cannot be disabled, made a member, given an end or removed. An
  administrator cannot remove their own account (409).
- 404 for an unknown `account_id`. 409 when the login is taken. 400 for a body that is not as
  above, or a name, login or password the server does not accept: a name is 1 to 64
  characters, a login 1 to 32 of `a-z`, `0-9`, `.`, `_` and `-`, a password 8 to 256 bytes.
- A member gets 403 (`not_allowed`) from the administrator's routes, its own account included:
  a member changes only its name and its password.

How: [accounts](../architecture/accounts.md).

## Invitations and reset links

An administrator invites a person by a link that works once, and gives a person who forgot
their password a link that sets a new one once. The person chooses their own login and password;
the administrator never knows either.

| Route | Needs | Body | Answer |
|---|---|---|---|
| `POST /api/v1/invitations` | administrator | `{"name", "role", "grants"?: [{"library", "level"}], "groups"?: [group_id, ...], "own_library"?, "ends"?, "account_ends"?, "relation"?: {"kind", "of"}, "current"?}` | 201 `{"invitation": invitation, "token"}`. Needs `current` when `role` is `administrator` |
| `GET /api/v1/invitations` | administrator | | `{"invitations": [invitation, ...]}`, newest first, no token |
| `GET /api/v1/invitations/{link_id}` | administrator | | `{"invitation": invitation, "token"?}`, the token only while the invitation is live, and never for one whose role is `administrator` |
| `POST /api/v1/invitations/{link_id}/remove` | administrator | `{}` | 200 `{"invitation": invitation}`, taken back |
| `POST /api/v1/accounts/{account_id}/reset` | administrator | `{"current"}` | 201 `{"token", "ends"}` |

**An invitation** is `{"link_id", "name", "role", "created", "ends"?, "state", "grants":
[{"library", "level"}], "groups": [{"group_id", "name"}], "own_library", "account_ends"?}`. `state` is `live`, `used`, `ended` or
`withdrawn`.

- The link is the app's or the page's own address with the token after a `#`:
  `<origin>/join#fi1_…` for an invitation, `<origin>/reset#fr1_…` for a reset link. A token is
  never put in a path or a query: the part after `#` is not sent to a server.
  The pages at `/join` and `/reset` are not served yet; the web change adds them.
- `own_library` is `true` unless given: the person gets a library of their own, which they own
  and no one else is granted. Its address (slug) is made from their login and its name is
  theirs. `ends` is when the link stops working, 7 days from now unless given; `account_ends` is
  the end of the account it makes. Both are
  times in UTC written `2027-01-31T00:00:00Z` and must be in the future (400). `"groups"` are
  the ids of groups the account joins when the invitation is used, in the same write as the
  account (400 for an id no group has); a group removed since is skipped. An invitation shows
  `"groups": [{"group_id", "name"}]`, leaving out a group that no longer exists. `"relation"`
  is `{"kind": "parent" or "partner" or "sibling" or "friend" or "relative", "of": member id}`:
  what the person joining is to that member ("Wei is `of`'s parent" for `parent`). 400 for a
  member that does not exist or another kind. Joining then makes the person's member and the
  fact, after the account and before the invitation is marked used; a fact the checks refuse by
  then is left out and the join goes on. An invitation shows `"relation": {"kind", "of"}` when it
  has one. Removing an account keeps its member, with its name and relations, and `has_account`
  is false.
- `current` is the password of the administrator who asks, as "`current`" under
  [Accounts](#accounts) says: 400 `current_needed`, 403 `wrong_current`, 429.
- An invitation's token is answered when it is made and again on `GET` while it is live. Once it
  is used, has ended or is taken back, it is never answered again and the server forgets it.
- The token of an invitation for an administrator is answered only when it is made. A `GET` of it
  while it is live has no `token`: say that the link was shown once, and offer to take the
  invitation back.
- A reset link's token is answered once, when it is made; the server keeps only its hash. It
  works once and for 24 hours. Until it is used the old password keeps working; using it stops
  every session and device token of the account. 409 for an account that is disabled, past its
  end or removed; 404 for an unknown account or invitation.
- A member gets 403 (`not_allowed`).

Whoever holds a link uses it from the page, without a session (`POST /api/join/look`,
`POST /api/join`, `POST /api/reset/look`, `POST /api/reset`, each with the token in its JSON
body). A link that was used, has ended, was taken back or never existed is answered 404, `this
link does not work`, the same for all four; wrong links from one address are slowed as wrong
passwords are (429).

## Guests

A person who holds a writer's collect link of an album is a guest. They have no account, no
session and no device token; none of those is looked at on these routes, and the link is no
credential anywhere else. Nothing here is under `/api/v1`, and no token is ever in an address.
Every answer is `Cache-Control: no-store`; thumbnails are `private, no-store`.

| Route | Needs | Body | Answer |
|---|---|---|---|
| `GET /c` | nothing | none | the guests' page, a document of its own (`no-cache`); the link's token is in the address's fragment, which never reaches the server |
| `GET /c/assets/{file}` | nothing | none | one of the files the guests' page names, as `/assets/{file}` for the page |
| `POST /c/guest` | the link's token, in the header `X-Fotela-Link` | `{"name"}` | 200 `{"album", "guests_see", "name"}` and a cookie |
| `OPTIONS /c/uploads` | a guest | none | 200, `Upload-Limit` |
| `POST /c/uploads` | a guest | the file | as an account's upload, in the guest's terms below |
| `HEAD /c/uploads/{id}`, `PATCH /c/uploads/{id}`, `DELETE /c/uploads/{id}` | the guest who began that upload | as for an account's upload | as there |
| `GET /c/mine` | a guest | none | `[{"id", "version"?, "waiting"}]`, this guest's files through this link, not in the trash, oldest first |
| `GET /c/album` | a guest of a link whose `guests_see` is true | none | `[{"id", "version"}]`, the album's files that are not waiting and not in the trash; 404 when the link does not let guests see |
| `GET /c/t/{asset_id}/{edge}` | a guest | none | a JPEG thumbnail (`edge` 256 or 1440) of one of their own files, or with `guests_see` of one of the album's; 404 for any other |

- `POST /c/guest` checks the link and sets the cookie `fotela_guest` (`HttpOnly`, `SameSite=Strict`,
  `Path=/c`, 30 days, `Secure` from an https page): the link's id and a secret the server made,
  whose hash is the guest's id. The server keeps nothing about a guest. `name` is 1 to 64
  characters with no control character and no mark that turns text around (the bidirectional marks U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069) (400): it is written to the journal for good. Asking again
  makes a new guest. A link that does not exist is 404; one switched off is 403 with code
  `link_off`; one past its end is 403 with code `link_ended`. Each of the three counts against the
  asking address as a wrong password does (429 after several).
- Every other route here answers 401 without the cookie, and the same 404, `link_off` and
  `link_ended` answers while the link is not live, an upload in progress included; except that the
  request that completes an upload whose link was removed while it was being sent is 403 with code
  `link_gone` (the bytes are removed).
- An upload carries the guest's name in the header `Fotela-Guest-Name` (percent-encoded UTF-8,
  the same rule as `name`; 400 when it is missing) with `Fotela-Name`. Before any byte is stored it is refused when: the
  file name does not end in an extension of a type the server takes (415); the whole length is not
  stated, by `Content-Length` of the whole file or `Upload-Length` (400); the link has taken
  all the files or bytes it may (403) or the disk, less what guests have begun and not yet sent,
  is below its floor for guests (507); the address (an IPv6 one by its first 64 bits, an
  IPv4-mapped one as IPv4) already has 4 uploads being received (429, `Retry-After`) or has begun
  120 in the last hour (429). An upload that has not moved for 15 minutes counts only the bytes it
  has received. `Location` is `/c/uploads/{id}`. The final answer never names an asset. A file the
  library already has is not stored again and is never taken out of the trash by a guest:
  `already_there` (200) when it is in the trash, waiting, or the link reviews files, `duplicate`
  otherwise; a link that has stopped working
  meanwhile gives 403 with its code and the bytes are removed.
- A file that a link which reviews takes waits (`"waiting": true` in `/c/mine`) until a writer
  lets it in, and no other read of the library shows it.

## Similar photos

Similar photos are groups of photos that look alike: copies of one picture (`kind` `copies`), or
different shots of one moment (`kind` `shots`). The server looks for them only after an
administrator turns it on. Until then `state` is `off` and the list is empty. Every route below
needs `writer` on the library. A request that is not as asked is 400, and an unknown library is
404, each with its `code` as in the errors table above.

| Route | Needs | Answer |
|---|---|---|
| `GET /api/v1/libraries/{slug}/similar?kind=&only=&after=&limit=` | writer | `{"groups", "total", "less_certain", "external", "next"?}` ([the list](#the-list-of-groups)) |
| `GET /api/v1/libraries/{slug}/similar/state` | writer | `{"state", "kept", …}` ([how far the looking is](#how-far-the-looking-is)) |
| `POST /api/v1/libraries/{slug}/similar/keep` | writer | `{"groups": [{"op_id", "kept", "distinct_id"?, "why"?}]}` ([settling groups](#settling-groups)) |
| `GET /api/v1/libraries/{slug}/similar/kept?after=&limit=` | writer | `{"kept": [{"distinct_ids", "at", "by"?, "photos"}], "total", "next"?}` ([kept groups](#kept-groups)) |
| `POST /api/v1/libraries/{slug}/similar/kept/clear` | writer | `{"cleared"}` ([kept groups](#kept-groups)) |

The two lists here page differently from the others: they have no `more` (there is another page
when there is `next`), and `limit` is 1 to 200, 50 when left out. A number outside that range is
brought into it.

An unknown `reason` (of a group), `how`, `step`, `waiting.reason` or `limited.reason` may come
later. Show it as nothing in particular, and do not fail on it.

### The list of groups

`kind` is `copies` (the default) or `shots`. `only` is `raw_pair`, `lined_up`, `same_second`,
`kept_before` or `not_measured`, and shows the groups that are less certain for that reason. Leave it out for all.
`total` counts the whole list as `kind` and `only` narrow it. `less_certain` counts, in the same
list, the groups that are less certain for each of the five words. `external` is true for an
external library. After a change, the list waits up to two seconds for its groups to be made
again before it answers.

Each group has:

- `id`, `kind` and `photos`.
- `label`, only when the group holds a RAW paired with a picture (`"raw_and_jpeg"`).
- `choices`: the ids of the `recommended`, `largest`, `smallest` and `best` photos.
- `reason`, why that photo is recommended: `most_detail`, `raw`, `has_details`, `has_video`,
  `whole_picture`, `sharpest`, `only_difference_is_size` or `imported_first`.
- `less_certain`: the words of `only` that apply to the group, often none. `not_measured` is for
  `shots` alone: the sharpness of one or more of them cannot be measured (a RAW), so `best` is only
  the largest, or the first imported. Do not call that photo the sharpest.
- `decided`: a number to send back when the group is settled.

Each photo has `asset_id`, `v`, `bytes`, `mime`, `position`, `video` and `named_faces`, and
`width`, `height`, `name`, `captured` and `camera` when they are known. `matches` lists the
photos it matches, each as `{"asset_id", "how"}` with `how` `fingerprint`, `lined_up`,
`same_second` or `raw`. It is left out for `shots`. `kept_with` lists the photos of the group it
was kept together with before, and is left out when there are none.

### How far the looking is

Only `state` and `kept` are always there. `state` is `off`, `paused`, `looking`, `waiting` or
`done`, and `kept` counts the kept groups. The other fields are left out when they say nothing.

| Field | When it is there |
|---|---|
| `speed` | Once an administrator has chosen: `paused`, `low`, `normal` or `full` |
| `external_left_out` | `true` for an external library while the looking is on and leaves such libraries out. `state` is then `off` |
| `progress` | `{"done", "total", "passed_over"}`, unless `state` is `off` or nothing is counted yet. `done` and `total` count the step that runs; `passed_over` are the photos that could not be looked at |
| `step` | While `looking`, with `progress`: `fingerprints`, `comparing` or `measuring` (the photos in groups, which the choices go by) |
| `seconds_left` | While `looking`, when it can be told: the time for this library and those the server looks through before it |
| `waiting` | While `waiting`: `{"reason", "photos"?}`. `reason` is `search_indexing`, `faces`, `backup`, `look_only` or `disk_full`. `photos` comes with `search_indexing` only |
| `without_vector` | The photos that were not compared because they have no search vector and none is on its way |
| `limited` | When only plain copies are looked for: `{"reason", "photos"?}`. `reason` is `search_off`, `search_paused`, `search_waiting`, `search_passed_over` or `model_unmeasured`. `photos` counts the photos this holds for, and is left out for `model_unmeasured`, which holds for all |
| `found` | With `progress`: `{"copies", "shots", "raw_pairs", "bytes"}`. `copies` and `shots` count the groups that wait for a person, and `raw_pairs` the RAW files paired with a picture in them. `bytes` is what taking every recommendation for copies frees, and 0 for an external library |
| `last_looked` | The time the library was last looked through to the end, once that has happened since the server started |

### Settling groups

The body is `{"groups": [{"op_id", "keep", "trash", "merge", "decided"}]}`, with 1 to 200 groups.
All five keys are needed, and another key is refused. `op_id` is a ULID the client makes. `keep`
and `trash` are lists of asset ids; `keep` holds at least one. `merge` asks that, when one photo
is kept, it gains what the trashed ones had (albums, tags and the like). `decided` is the group's
`decided` as the client was shown it.

The answer has one entry for each group, in the same order. A group that is refused does not stop
the others. `kept` is true when the group was settled. When it is false, `why` is a sentence for
people (for example, one of the photos is in the trash, or somebody decided about these photos
since). `distinct_id` is there only when this group recorded that its photos stay together, which
needs two or more photos in `keep` that were not kept together before.

A repeated request is harmless: a group whose `op_id` was recorded before is answered as kept,
with its `distinct_id`, and nothing is done again. So give each new decision a new `op_id`. A
second group with the same `op_id` in one request is refused when the first one records anything.

### Kept groups

The list is the newest first. `distinct_ids` are the decisions that keep these photos together.
`at` is when they were first kept. `by` holds the `account_id` and `name` of who kept them, and is
left out when that was not an account or the account was removed. Each photo has `asset_id` and
`v`, and `trashed` is `true` only when it is in the trash. `total` counts the kept groups, and
`after` takes the `next` of the answer before.

The body of a clearing is `{"ids": ["<distinct_id>", …]}`, with 1 to 1,000 ids, or
`{"all": true}`, and not both. An id clears its whole group. `cleared` counts the groups cleared,
not the ids.

## Changing things

| Route | Needs | Body | Answer |
|---|---|---|---|
| `POST /api/v1/libraries/{slug}/ops` | writer | `{"op_id", "op", "args"}` | `{"op_id", "seq", "duplicate"}` |
| `POST /api/v1/libraries/{slug}/batch` | writer | the same | `{"op_id", "seq"?, "duplicate", "left_out": [ids]}` |

- `op_id` is a ULID that the client makes. Sending the same `op_id` again records nothing and
  answers `duplicate: true`, so a client may retry freely. The server remembers the last
  100,000 records; an `op_id` older than that would be recorded again.
- The operations and their `args` are in the journal table of
  [the on-disk format](on-disk-format.md). `/ops` takes every one of them except `asset.purge`,
  which is refused (400): purging is done only on the server; and `faces.enable` and
  `faces.model`, also refused (400): an administrator turns faces on with
  `POST /api/admin/libraries/{slug}/faces` and chooses the model, one for the server, with
  `POST /api/admin/faces/model`. A new person and their first face are two requests,
  `person.create` then `face.assign`.
- `/ops` refuses an operation that names an asset the library does not have. `/batch` takes one
  list operation (`tag.add`, `tag.remove`, `favorite.set`, `album.add`, `album.remove`,
  `asset.trash`, `asset.restore`) on up to 1,000 assets, leaves out the missing ones, and names
  them in `left_out`. It has no `seq` when nothing was left to record.
- `album.grant` must name an account that can be used: not disabled, past its end or removed
  (400 `no such account`).

## Not settled before the first app release

Nothing is open. Two tests hold this doc to the server:
`the_app_contract_names_every_promised_route_and_no_other` (`crates/fotela/src/serve.rs`) fails
when a route under `/api/v1`, `/t/` or `/o/` is missing here or named here but not served, and
`version_1_answers_have_exactly_these_fields` (`crates/fotela/tests/app_interface.rs`) pins every
answer field by field, with the upload answers pinned by
`every_upload_answer_leaves_out_what_is_not_known_and_an_error_names_its_code`
(`crates/fotela/tests/upload.rs`) and the server's by
`the_server_resources_say_the_machine_the_server_s_share_of_it_and_its_storage`
(`crates/fotela/tests/console.rs`). Neither checks the prose: a changed meaning still needs this
doc changed by hand.

## Not verified

- Only the iOS backup prototype has used these routes from a phone (2026-12-02, iOS 27.2.1):
  discovery, the device login, `libraries` and uploads. No app reads `changes`, and neither does
  the page that ships with the server.
- Apple's background upload was tried (2026-12-02): it sends `Upload-Draft-Interop-Version: 6`
  and `Upload-Complete: ?1`, so it gets the `104`; it keeps every header the app sets; and the
  `BackgroundUploadURLBase` the app is built with need not be the server's address. Not seen: a
  preflight (so whether a bare `Upload-Limit` is accepted is still open), a resumed upload, and
  what Apple does when the preflight answers `501`. Details in
  [uploads](../architecture/uploads.md) §30.10.
- Android was tried on emulators only (Android 9, 14 and 16, 2026-12-20, over plain `http` on the
  same computer): login, `has`, uploads byte for byte the same, also while the app is closed, a
  server that stops and comes back, and a revoked device; and the timeline, pictures, albums, people,
  accounts, invitations, sharing and collect links of the app's screens. Not seen: a real phone, and
  a resumed upload from a phone.
