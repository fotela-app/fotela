# Design

## Context

`serve.rs` binds 127.0.0.1, answers only a loopback `Host`, and takes changes only from its own page (`Origin`, `X-Fotela-Request: 1`, JSON). It opens the data directory as the one writer and hands the `Instance` to the writer thread (`Writer`); read requests use the `Viewer`. A failed `Writer::run` closure stops the writer for good. `/t/<asset_id>` and `/o/<asset_id>` carry no library; the index knows each asset's library and follows merge aliases. `MetaStore::put_doc` writes a whole document atomically and creates its directory; `meta/system/` is skipped by the library listing (no `library.json`) and the slugs `system` and `audit` are already refused.

## Goals / Non-Goals

**Goals:**

- A person logs in and sees exactly the libraries granted to them; a reader cannot change anything.
- The durable set restores everything: accounts are a file under `meta/`, not rows.
- A data directory without accounts behaves byte for byte as before (existing tests and `fixtures/plain-v1` untouched).
- Usable with 10 to 30 accounts.

**Non-Goals:** listening beyond loopback, TLS, OIDC, share tokens, per-album permissions, groups, the audit log, creating libraries in the browser, deleting accounts.

## Decisions

Decisions marked (user) were made by the user on 2026-11-28; the others are the leader's and were shown to the user in the agreed summary.

**1. Loopback only in this change (user).** No `--listen`. The existing `Host` and `Origin` guards stay as they are and run before everything below.

**2. Full management in the browser; `serve` writes the account document (user).** The fourth thing `serve` writes. It goes through `Writer::run` like every other write. A refusal (login name taken, last administrator) is an `Ok` value carrying the reason, never an `Err`: an `Err` stops the writer. Only a failure to write the document is an `Err`, and stopping is then right (same rule as the journal). The whole read, change and write of the document happens inside one `Writer::run` closure, so two changes cannot interleave. Password hashing never runs on the writer thread: the handler hashes first, on a blocking thread and under the two-hash cap of decision 9 (login, setup, create, reset and change alike), and hands the closure the finished hash.

**3. Login everywhere once an account exists, with `serve --no-login` (user; the flag's form is the leader's).** Three states:

| State | A request without a session is | Actor of its writes |
|---|---|---|
| no account exists | everyone, as today (may create the first administrator) | `web` |
| accounts exist | refused with 401 | — |
| accounts exist, `--no-login` | the administrator | `web` |

A request with a valid session is that account in every state. `--no-login` is per run and stored nowhere; `serve` prints that it is on.

**4. One document, not in the index.** `meta/system/accounts.json`, through `put_doc(DocScope::System, "accounts.json")` (a new scope in `fotela-store` for documents under `meta/system/`, so the core still names no place inside the data directory):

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
      "grants": [{ "library_id": "<library id>", "level": "owner" }]
    }
  ]
}
```

Byte rules as for the sidecar (two-space pretty printing, struct order, one trailing newline, absent optional values omitted, unknown keys kept and written after the known ones). `role` is `administrator` or `member`; `level` is `owner`, `writer` or `reader`. Grants name the library by id, as `watch.json` does, so renaming a slug changes nothing. A `v` greater than 1 is refused. `serve` loads the document once at start and keeps it in memory; every change replaces the document on disk first and the copy in memory after. Rejected: index tables (a `SCHEMA_VERSION` bump and a second copy of the truth for at most a few dozen rows); a system journal (design 10 and 13.2 already say snapshots).

**An unreadable document is never "no accounts".** If the file exists and does not parse, `serve` refuses to start and `verify` reports `accounts-unreadable`. Falling back to the open state would hand every library to whoever asks.

**5. Rules for accounts.**

- `login`: 1 to 32 characters of `a-z 0-9 . _ -`, compared after ASCII lower-casing; unique. `name`: 1 to 64 characters, no control characters.
- Password: 8 to 256 bytes. Argon2id, 19 MiB, 2 passes, 1 lane, a 16-byte random salt, stored as a PHC string so the parameters can change later. Tests lower the cost through `FOTELA_DEBUG_TUNING`.
- Whenever any account exists, at least one enabled administrator exists: the first account created must be an administrator (in the browser and on the command line), and the last enabled administrator cannot be disabled or made a member.
- An account is never deleted, only disabled: journal records keep naming it.
- The administrator has every library without a grant (they own the files on disk; privacy is between members). Only administrators change accounts and grants. `owner` behaves as `writer` in this change; `share-links` and `trash-and-gc` will use the difference.

**6. Sessions in memory.** 32 random bytes from `getrandom`, as 64 hexadecimal characters in the cookie `fotela_session_<port>` (`HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000`; no `Secure`, since the server speaks plain HTTP on loopback only, and the `--listen` change revisits it). The port is in the name because browsers scope cookies by host, not port: two fotela servers on one machine would otherwise overwrite each other's session. The server keeps only the BLAKE3 hash of the token. A session ends after 30 days without a request, on logout, on restart, when its account is disabled, when an administrator resets its password, and (all but the one making the request) when the person changes their own password. At most 10 sessions per account and 1000 in all; the oldest goes. Rejected: stateless signed tokens (cannot be revoked).

**7. One guard, driven by a table.** Every route is declared in one table with what it needs, and the router is built from that table, so a route cannot exist without a declaration; a test walks the table against the real server.

| Needs | Routes |
|---|---|
| nothing | `/`, `/app.css`, `/app.js`, `/favicon.ico`, `GET /api/session`, `POST /api/session`, `POST /api/setup` |
| a session | `DELETE /api/session`, `POST /api/account/password`, `GET /api/libraries` (answers only granted ones), `GET /api/time-zones` |
| reader on the library | `GET /api/timeline` (library in the query), `GET /api/libraries/<slug>/time-zone`, `/t/<asset_id>/<edge>`, `/o/<asset_id>` |
| writer on the library | `POST /api/libraries/<slug>/ops`, `POST /api/libraries/<slug>/time-zone` |
| administrator | `GET /api/watch`, `GET /api/accounts`, `POST /api/accounts`, `POST /api/accounts/<account_id>` |

Answers: no session 401; a library or asset the account has no grant on 404, the same answer as for one that does not exist, and before any decoder runs; a grant that is too low 403; a member on an administrator route 403. For `/t/` and `/o/` the guard asks the viewer for the asset's library (a new `Viewer::library_of`, following merge aliases). `asset.purge` stays refused for everyone. A time-zone conversion started from the page keeps recording actor `time-zone`, as today; only the write route's records name the person.

**8. Routes for accounts.**

- `GET /api/session` → `{"account": {"account_id","login","name","role"} | null, "setup": bool, "no_login": bool}`.
- `POST /api/session` `{"login","password"}` → 200 and the cookie, or 401 with one message for a wrong password, an unknown login and a disabled account, or 429 with `Retry-After`.
- `DELETE /api/session` → 204, cookie cleared. Like every request that is not GET or HEAD it passes the existing own-page check, so the page sends it with `Content-Type: application/json` and the body `{}`.
- `POST /api/setup` `{"login","name","password"}`: creates the first administrator and logs in; 409 once any account exists.
- `POST /api/account/password` `{"current","new"}`.
- `GET /api/accounts` → accounts without the password field, with grants by slug; `POST /api/accounts` `{"login","name","role","password"}`; `POST /api/accounts/<account_id>` with any of `{"name","role","disabled","password","grants":[{"library","level"}]}` (grants replace the whole list).

No answer and no log line ever contains a password, a hash or a token.

**9. Guessing.** Keyed by the pair (peer address, lower-cased login as sent), in memory, at most 10 000 pairs (when full, the pair with the fewest failures goes, so a flood of new names cannot push a locked name out). After the 5th consecutive failure the next attempt is refused with 429 until `2^(n-5)` seconds (at most 30) have passed since the last one; after 20 failures the pair is refused for 15 minutes; a success clears it. A refused attempt does not hash. An unknown login is hashed against a fixed dummy hash and counted the same way, so it cannot be told from a wrong password by answer or time. At most two hashes run at once; further logins wait. On loopback every address is 127.0.0.1, so in this change the lock-out is in effect per login name: any local user or page-less client can keep one name locked. `--no-login` is the way out, and the pair key is what makes this stop once the server listens elsewhere. The numbers are `Tuning` values, settable in tests through `FOTELA_DEBUG_TUNING` (20 real failures take over five minutes). Rejected: a lock-out per account from any address (anyone could lock a family member out once the server listens elsewhere).

**10. Command line.** `fotela account create <login> [--name <name>] [--admin]` reads the password from the first line of standard input (no new dependency for a hidden prompt; the command says so when standard input is a terminal); `fotela account list`. Both refuse while a server runs, like every command. Everything else is done in the browser.

**11. The page.** Still three static files, no inline script. On load it asks `GET /api/session`. While no account exists (`setup` true) it shows the timeline as today, with a "Set up accounts" button that opens the first-administrator form: a household that wants no accounts never has to make one. With accounts, no session and no `no_login` it shows the login form; otherwise the timeline. Any 401 from an API call returns it to the login form. A menu shows who is logged in, changes the password and logs out; administrators get an "Accounts" page: a list (login, name, role, state), a form to add one, and per account a list of libraries with a level each. Lists, not a grid, so 30 accounts and a dozen libraries stay usable.

## Risks / Trade-offs

- Thumbnails are cached by the browser as `immutable`; after logout the browser can still show ones it already has. Accepted: they were shown to that browser legitimately.
- Until `--listen` exists, login protects only against other users and pages of the same machine. The value of this change is that the next one adds a listener and nothing else.
- Another server on 127.0.0.1 (any port) is sent the session cookie by the browser, since cookies ignore the port. Accepted on loopback; the token is useless without reaching fotela's port, which such a process can anyway.
- `--no-login` on a machine with other local users gives them every library. It is off by default and announced at start.
- A password on the command line's standard input is visible while typed on a terminal.
- This is security-relevant code; it gets `/security-review` on the whole diff before the leader calls it done.

## Open Questions

None that block the briefs. Left for `--listen`: `Secure` cookies, configured origins, whether a proxy's forwarded address is trusted for decision 9.
