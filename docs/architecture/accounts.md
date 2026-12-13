---
title: Accounts, login and library grants
status: current
last_reviewed: 2026-12-13
applies_to: [crates/fotela-protocol/src/accounts.rs, crates/fotela-core/src/accounts.rs, crates/fotela/src/auth.rs, crates/fotela/src/interface.rs, crates/fotela/tests/accounts.rs]
---

# Accounts, login and library grants

Design §27. Accounts are truth, in one document, `meta/system/accounts.json` (`fotela-protocol/src/accounts.rs`, golden test; written whole through `DocScope::System`); they are not in the index. `fotela-core/src/accounts.rs` holds the rules and Argon2id hashing; a refusal (login taken, last administrator) is the inner `Ok(Err(Refusal))`, never an `Err`, because these run inside `Writer::run`. A document that exists and cannot be read stops `serve` from starting and is reported by `verify` (`accounts-unreadable`); it is never treated as "no accounts".

Devices (design §28): `POST /api/v1/devices` takes a login name, the password and a device name and answers once with a token (`fd1_` + 64 hex); only its BLAKE3 hash is stored, in the `devices` list of the account document (not written while empty, `v` still 1). A token ends when it is revoked, and in the same rewrite that disables its account or sets its password; it never expires. There are two ways in and they never mix: the session cookie (every browser check as before), or `Authorization: Bearer <token>`, which is that token's account without the `Origin` and `X-Fotela-Request` checks. Both at once is 400; a bad `Bearer` (an empty one too) is 401 on every route and never the open administrator; another scheme (`Basic`) is ignored. A change with a token is held to the same body rule as any other: a route that takes JSON needs `Content-Type: application/json`. The throttle's address is the peer, or the last `X-Forwarded-For` entry when the peer is a `--trust-proxy` address; at most `login_queue` (32) logins wait for a hashing permit.

Three states: no account (everything open as before, actor `web`); accounts (no session: 401); accounts with `serve --no-login` (no session: the administrator). A session's writes carry actor `user:<account_id>`. Every route is an entry in `serve.rs` `table()` with what it needs (nothing, a session, reader or writer on the library, administrator); the router is built from that table and `fotela debug routes` prints it. `auth::decide`, called only from `admit` inside `guard` (after the `Host` and own-page checks), answers 401, 404 (a member's ungranted library or asset, indistinguishable from a missing one, before any decoder permit) or 403. `/t/` and `/o/` find their library through `Viewer::library_of`. The libraries the guard knows are the server's one list (`serve::Libraries`, read at each request), which a library created while `serve` runs joins. Sessions (`session.rs`) are in memory only, the cookie is `fotela_session_<port>`; `throttle.rs` slows guessing per (address, login); `login.rs` and `admin.rs` are the routes. Hashing and verifying run on blocking threads, two at a time, never on the writer thread; the in-memory document is replaced, and sessions ended, inside the same `Writer::run` closure that wrote the document. `crates/fotela/tests/accounts.rs` walks every route as every kind of person and pins what each route needs. Tests hash cheaply through `FOTELA_DEBUG_TUNING` (`password_memory_kib=64,password_passes=1`); a test that sets that variable itself must repeat those keys.

## 27. Accounts, login and grants per library

OpenSpec change `accounts-and-auth` (2026-11-28), plan §3.16. `serve` knows who asks: local accounts, login sessions, two roles (administrator and member), and per-library grants of owner / writer / reader. It is built for a large family of 10 to 30 people (decided by the user). Accounts were built while `serve` still listened only on this computer; listening on other addresses and device tokens came the same day, in §28.

### 27.1 The account document

- Accounts are **truth**, not a cache: one document, `meta/system/accounts.json`, rewritten whole on every change, through `MetaStore::put_doc(DocScope::System, "accounts.json")`. `DocScope::System` is the store layer's scope for `meta/system/`, so the core layer still builds no path inside the data directory; `system` and `audit` already could not be the slug of a library.
- It is not in the index: there is no table, and `equivalence` is not involved. `serve` reads it once at start and keeps it in memory, and after that each change is first written to disk and then replaces the copy in memory. Deleting `db/` or rebuilding the index has no effect on accounts.
- The format (`fotela-protocol/src/accounts.rs`, with a byte-for-byte test):

```json
{
  "v": 1,
  "accounts": [
    {
      "account_id": "<ULID>",
      "login": "anna",
      "name": "Anna",
      "role": "administrator",
      "password": "$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>",
      "disabled": false,
      "created": "2026-11-28T10:00:00Z",
      "grants": [{ "library_id": "<the library's id>", "level": "owner" }]
    }
  ]
}
```

  The byte rules are those of the sidecar (two-space indent, the order of the struct, one newline at the end, unknown keys kept and written after the known keys). `role` is `administrator` or `member`, and `level` is `reader` < `writer` < `owner`. A grant is recorded by the library's id. It refuses to read when `v` is not 1. **It is a fixed format**, which, like those items in §11, only grows and never changes.
- **A document that cannot be read is never taken as "no accounts"**. When the file is there and cannot be parsed: `serve` refuses to start (exit code 1), `verify` reports `accounts-unreadable`, and every function that changes accounts returns an error and does not overwrite it. Falling back to "no accounts" would hand every library to anyone who asks.
- The rules (`fotela-core/src/accounts.rs`): a login is 1 to 32 characters of `a-z 0-9 . _ -`, stored in lower case and compared without regard to case, and a disabled account still holds its name; a display name is 1 to 64 characters; a password is 8 to 256 bytes. As long as there are accounts, there is at least one administrator that is not disabled: the first account must be an administrator, and the last administrator can be neither disabled nor lowered to a member. **Accounts are only disabled, never deleted**, so that the `user:<id>` in the journal always matches a person. An administrator has every library without a grant (he could reach the files on the disk anyway; privacy is a matter between members); only an administrator can change accounts and grants; `owner` makes no difference from `writer`: no route needs more than `writer` (`Needs` in `crates/fotela/src/auth.rs`), and putting assets in the trash and taking them out needs `writer`. It was kept for sharing and the trash.
- Password: Argon2id, 19 MiB, 2 passes, 1 thread, a 16-byte random salt, stored as a PHC string, and checked with the parameters written in the string, so the parameters can be tuned later. A string whose parameters exceed 256 MiB, 8 passes or 8 threads never counts and is simply taken as wrong (a document edited by hand or with bad intent must not let one login eat several GB of memory). Measured on 2026-11-28 on a Mac: one hash takes 17 milliseconds in a release build, 201 milliseconds in a debug build; tests use `FOTELA_DEBUG_TUNING` to bring the cost down to 64 KiB and 1 pass, and another test pins the real defaults.

### 27.2 Three states

| State | A request with no session | The actor that its write operations record |
|---|---|---|
| No account at all | As before, anyone may (on a new server, with no photos yet, the page shows only its first-run wizard; one with photos shows them and offers "Set up accounts"; under `--no-login`, the libraries and "Set up accounts") | `web` |
| There are accounts | 401 | — |
| There are accounts, and it was started with `serve --no-login` | Taken as the administrator | `web` |

A request with a valid session is that account in every state, and the actor that the write API records is `user:<account_id>` (this form was already in the table in §5.4; those without a colon, such as `takeout`, `time-zone` and `scan`, are still the command's own name, and changing the time zone on the page still records `time-zone`). `--no-login` covers only this one run, is not written to disk, and prints one line at start; it is also the way out after the administrator's password was forgotten. A data directory with no accounts behaves byte for byte as it did before accounts existed.

### 27.3 One gate, following one table

Every route, together with what it needs, is written in one table in `serve.rs` (`table()`), and the router is generated from this table, so no route exists that is not in the table; `fotela debug routes` prints the table. There is only one function that decides (`auth::decide`), called in only one place (`admit`), after the existing `Host` check and the check "accept changes only from our own page", so the security response headers still land on every answer.

| Needs | Routes |
|---|---|
| Nothing | The page's addresses and `/assets/{file}` (§32), `/favicon.ico`, `GET /api/v1`, `GET /api/v1/session`, `POST /api/v1/session`, `POST /api/setup`, `POST /api/v1/devices` (§28), `OPTIONS /api/v1/libraries/{slug}/uploads` (the upload preflight, §30) |
| A session | `GET /api/v1/shared`, `GET /api/v1/people`, `DELETE /api/v1/session`, `POST /api/account/password`, `GET /api/v1/libraries` (gives only the libraries with a grant), `GET /api/time-zones`, `GET /api/v1/devices`, `DELETE /api/v1/devices/{device_id}` |
| Read access to that library, or an album of it shown to the account ("reader or shown") | `GET /api/v1/albums/{album_id}`, `GET /api/v1/albums/{album_id}/assets`, `GET /api/v1/assets/{asset_id}`, `/t/{asset_id}/{edge}`, `/o/{asset_id}` |
| Read access to that library | `GET /api/v1/libraries/{slug}/timeline`, `GET /api/v1/libraries/{slug}/trash`, `GET /api/v1/libraries/{slug}/changes`, `GET /api/libraries/{slug}/time-zone` |
| Write access to that library | `POST /api/v1/libraries/{slug}/ops`, `POST /api/libraries/{slug}/time-zone`, `POST /api/v1/libraries/{slug}/uploads`, `POST /api/v1/libraries/{slug}/has`, `GET` / `PATCH` / `DELETE /api/v1/uploads/{id}` (only the upload's creator; anyone else gets 404, §30) |
| Administrator | `GET /api/watch` (it gives paths on the host), `GET /api/backup`, `POST /api/backup/start`, `POST /api/backup/folder`, `GET /api/accounts`, `POST /api/accounts`, `POST /api/accounts/{account_id}`, `GET /api/admin/server`, `GET /api/admin/jobs` (the console, [serve](serve.md)), `GET /api/v1/server` (the server's resources, from the page or an administrator's device, [serve](serve.md)), `POST /api/admin/watch`, `POST /api/admin/watch/change`, `POST /api/admin/watch/remove` (adding a folder and turning deletion on ask the password again, [watched folders](watched-folders.md) §26.1), `POST /api/admin/libraries`, `POST /api/admin/libraries/{slug}/scan` (creating an external library asks the password again, [external libraries](external-libraries.md) §24.6; a new library is granted to nobody), `POST /api/admin/verify`, `GET /api/admin/folders` (the subfolders of a folder on the server, [serve](serve.md), "The folder browser"), `POST /api/admin/folder-dialog` (only from the computer fotela runs on, [serve](serve.md), "The folder dialog"), `GET /api/admin/trash`, `POST /api/admin/trash/empty` (emptying asks the password again, [trash](trash.md) §33.4) |

`what_each_route_needs_is_exactly_this` (`crates/fotela/tests/accounts.rs`) pins every entry: method, path, what it needs, who may send it a change, and its body kind.

- No session: 401. A member who asks for a library that has no grant for him, or for an asset in such a library: **404, the same answer as "does not exist at all"** (the same status, body and response headers), and it is given before a decoder permit is taken and before any file is opened. Not enough access: 403. A member who touches an administrator's route: 403. `asset.purge` is still refused for everyone.
- The addresses of `/t/`, `/o/` and `/api/v1/assets/` do not hold the library: the guard first asks `Viewer::library_of` (it reads only the index, follows the alias of a merge, and is the same resolution that the handler uses). For a `{slug}` route the guard decodes the path parameter as the handler's own `Path` does, so the guard and the handler see the same library.
- A method that is not in the table is 405 and a path that matches nothing is 404, answered by `no_method` and `no_route` in `serve.rs` (`method_not_allowed_fallback` and `fallback`, both inside the guard) with `{"error", "code"}` like every other error. They are not routes and are not in the table.

### 27.4 Sessions, login and guessing passwords

- A session is only in memory: 32 random bytes (`getrandom`), written as 64 hexadecimal characters into the cookie `fotela_session_<port>` (`HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000`; `Secure` is added when the request that sets or clears it comes from an https `Origin`, §28.1). The port is in the name because browsers separate cookies by host and not by port; it is the port the request came to (`auth::cookie_name`, from the connection), so while a listening change waits to be kept and the server listens on two ports, each takes its own cookie (§28.9). The server keeps only the BLAKE3 hash of the token. A session ends after 30 days of not being used, on logout, on restart, when the account is disabled, and when an administrator resets the password; when a person changes their own password, the other sessions end and the current one stays. Each account has at most 10 and the total is at most 1000, and the one that has not been used for the longest time is pushed out.
- Routes: `GET /api/v1/session` (who is there, whether the first administrator can be made, whether `--no-login`), `POST /api/v1/session` (login), `DELETE /api/v1/session` (logout), `POST /api/setup` (when there is no account, makes the first administrator and logs in; 409 once there are accounts), `POST /api/account/password` (needs the current password), `GET|POST /api/accounts`, `POST /api/accounts/<id>` (rename, role, disable, reset the password, replace the grants as a whole). A wrong password, a login that does not exist and a disabled account are the same 401; for a login that does not exist, a fixed fake hash is computed all the same. No answer and no log holds a password, a hash or a token.
- **Hashing and checking are done only on blocking threads, at most two at a time**, and not on the writer thread. The "read, change, write" of the account document is all inside one `Writer::run` closure; a refusal by the rules is a value inside `Ok`, not an `Err` (an `Err` would stop the writer thread for good), and only a real failure to write is an `Err`. **The replacement of the copy in memory and the ending of sessions are also done inside the same closure**: if they were done in the handler after the write, two changes could land in memory in the opposite order (an account that the administrator had just disabled would "live" again), and when the client disconnects midway they would not be done at all. After the login has made the session, it compares once more with the current document, and if the password or the disabled state changed in the meantime, it withdraws this session.
- Guessing passwords: failures are counted per (peer address, login), for at most ten thousand pairs. From the 5th failure on, the next attempt has to wait `2^(n-5)` seconds, capped at 30 seconds; after 20 failures the pair is refused for 15 minutes; one success resets to zero; a refused attempt does no hashing. When the table is full, the one with the fewest failures is pushed out first, so that nobody can push an already locked name out and make it count again by using a great many other names. The address is the peer of the connection, or, when the peer is a `--trust-proxy` address, the last `X-Forwarded-For` entry (§28.5). **When `serve` listens only on this computer, every address is 127.0.0.1, so in effect it locks per login**: anyone on this machine can keep a name locked, and the way out is `--no-login`. The same holds behind a reverse proxy that is not named by `--trust-proxy`. At most 32 logins wait for a hashing permit; any more get 503 at once (§28.5).

### 27.5 Command line and web page

- `fotela account create <login> [--name <display name>] [--admin]`: the password is read from the first line of standard input (no dependency was added for "do not echo"; when run on a terminal it says that the input is visible), and `fotela account list`. Like the other commands, it cannot be used while the server is running. Everything else is done on the web page.
- The page (§32) first asks `GET /api/v1/session`. With no account, login on and no photos yet it shows only the first-run wizard, whose first step creates the first administrator (§32.13 in [the web page](web-page.md)); with no account and photos already there it shows them and offers "Set up accounts", which leads to the wizard; with no account under `--no-login` it shows the libraries and offers "Set up accounts", which leads to the wizard; with accounts and nobody logged in it shows only the login form; any request that gets 401 resets every query and goes back to the login form. After login it offers "Change password" and "Log out"; an administrator also has "Accounts" in the settings, where he can add accounts and change the name, the role, disable, reset the password, and choose "No access / Reader / Writer / Owner" for each library. Under `--no-login` it shows "Login is off". React puts text that others filled in into the page as text.

### 27.6 Verification

- `accounts.rs` requests every route that `fotela debug routes` prints, as each of six kinds of person (not logged in, a member with no grant at all, read-only, writer, owner of another library only, administrator), and compares with what the table says it "needs"; `what_each_route_needs_is_exactly_this` pins the table itself. On 2026-11-28, when the declarations of three routes were deliberately loosened (`/o/` changed to need only a session, the write API changed to need only read access, `/api/watch` changed to need only a session), 4 tests failed.
- "No grant" and "does not exist" are compared item by item for status, body and response headers (the timeline, the thumbnail, the original, `role=live_video`, the two time-zone routes, the write API; for a merged asset, the id of the absorbed one too). After a person with no grant asks for a thumbnail, there is nothing in `derived/`, and the control group (a person with a grant asks for the same one) gets one more file.
- After a whole round of making accounts, logging in, typing a wrong password, changing a password, resetting, and logging out, every password that was used and every session token is searched for in every file of the data directory and in all the output of the server, and none is found.
- The "forgot the administrator's password" path has a test: under `--no-login`, reset the password without a session, restart without this flag, and the old password cannot log in while the new one can (`accounts.rs`: `a_lost_administrator_password_is_reset_under_no_login_and_holds_after_a_restart`). When it was built (2026-11-28), the highest `rust-version` among the 12 crates it added plus `getrandom` was 1.87 (`ctutils`), within 1.89.
- The page of that time was walked three times in headless Chrome on 2026-11-28 (a synthetic data directory, two libraries; the third time with `--no-login`): making the first administrator, logging in, typing a wrong password, changing the password, clicking once after the session had been cleared behind the page's back, logging out; the administrator adding a member, granting read-only access to one library on the page, and logging in as that member, who sees only that library and cannot write to it. There was no page error. The page now is §32; its checks are in §32.5.
- A first version got these wrong, and each is now fixed: trusting the parameters in the PHC string without any limit when checking a password; the debug output of `AccountChange` could bring out the hash; the "last used time" of a session could be turned back by a late request; the replacement of the account document in memory could be out of order or left undone; when login and a password change ran at the same time a session could be opened with the old password; when the rate-limit table was full it pushed out by time, so a locked name could be pushed out. A security review that read the code only (2026-11-28) found nothing "high" or "medium". It mentioned one below the threshold: when `album.create` checks whether an album id exists already, it does not separate the libraries (`validate_op` in `fotela-index/src/apply.rs`), so a person with write access to one library can find out that some album id exists in another library; only the fact of "exists" leaks, and an album id is an opaque string that the client decides itself, so it was not changed.

### Albums belong to the library (D22)

An album belongs to its library, not to the account that made it (plan D22). Every account that may write a library (level `writer` or `owner`) changes every album in it: rename, add, remove, delete, share. Nobody has an album of their own. For the same reason, an account that deletes a photo another person uploaded moves it to the library's shared trash, and the journal record names who did it: `actor` is `user:<account_id>`, as for every write of a session. Only an administrator gives or removes library grants (`POST /api/accounts/{account_id}`); a writer cannot pass their access on. `owner` grants nothing more than `writer` today; the level is kept for later.

### An album shown outside its library

An album can be shown to an account that has no grant on its library. Three journal operations do it, and any writer of the library may send them through `POST /api/v1/libraries/{slug}/ops`:

- `album.share` with `shared: true` or `false`: the switch.
- `album.grant` with `account_id` and `level`: names an account. `reader` is the only level.
- `album.revoke` with `account_id`: takes the name off.

An album is **shown to A** when its sharing is on and a grant names A. With sharing off, the names stay and nothing is shown; on again, they work again.

What an account that is shown an album may reach is exactly the routes that need "reader or shown" (`Needs::Shown`, [the server](serve.md)): `GET /api/v1/albums/{album_id}`, `GET /api/v1/albums/{album_id}/assets`, `GET /api/v1/assets/{asset_id}` (for an asset in a shown album that is not in the trash), `/t/{asset_id}/{edge}` and `/o/{asset_id}` for the same assets, and `GET /api/v1/shared` and `GET /api/v1/people`, which need only a session. Everything else of the library answers 404, the same answer as "does not exist": the timeline, months, trash, tags, the other albums, the write routes, the changes feed, and everything about faces (the face routes, `/t/{asset_id}/face` and the detail's `faces`, [faces](faces.md)) too. An album grant is never a library grant. A member who has a level on the library is let in by that level, not by the album.

**Why the grant is in the journal and not in `accounts.json`**:

- It dies with the album. `album.delete` removes its grants, and an album id used again starts with none. A grant in the account document would outlive the album and attach to the next one with that id.
- An older build ignores operations it does not know, so it shows nothing of the album to anyone outside; the format of the account document does not change.
- The account document stays what an administrator writes, and the journal stays everything a person decides about the library's content.

`album.grant` sent through the route is refused with 400 `no such account` unless it names an enabled account (`refuse_unknown_account` in `serve.rs`). Replay keeps any grant that is well formed, because the account may be disabled or back later; an id that is not an account id, or a level other than `reader`, is skipped on replay. The check is of the argument, not of who may send it: that is still `auth::decide`.

### 27.7 Not done, not verified

- TLS in `serve` itself: it is left to a reverse proxy (§28.6).
- External authentication such as OIDC; share tokens; album grants of a level other than reader; groups of accounts; an audit log (`meta/audit/`); making a library on the web page; deleting an account; self-registration.
- Logging out with a cookie that is already invalid gets 401, and the cookie is not cleared (the page goes back to the login form anyway, and the next login overwrites it). For thumbnails that the browser caches as `immutable`, after logout the same browser can still show those that it has already seen.
- The expiry after 30 days of not being used has only a unit test, and nobody waited for it against a real server. Firefox was not tried; Safari only on a phone (§32.5). How it looks with thirty accounts shown at once has not been looked at. On Windows and Linux this code has run only in CI.
- The id check of `album.create` does not separate libraries (see the end of §27.6); when albums get a screen, it will be decided whether to check per library, and that would touch the semantics of an existing operation.
- A document made by hand with no administrator that is enabled: nobody can manage accounts, and `--no-login` has to be used to get in and restore an administrator. When the same library has two grants written under one account (which can only appear by hand), the higher one is taken.

---
