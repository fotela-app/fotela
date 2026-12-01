# Design

## Context

After `accounts-and-auth` (design doc §27): every route is an entry in `serve.rs` `table()` with what it needs, `auth::decide` is the one decision, and `Auth::identify` turns a request into an identity from the session cookie. The guard first checks `Host` against two hard-coded loopback names and, for anything that is not GET or HEAD, runs `refuse_change`: the server's own `Origin`, `X-Fotela-Request: 1`, and a JSON body. The listener is bound to `Ipv4Addr::LOCALHOST`. Sessions are in memory. The throttle keys on the peer address. `Cargo.lock` holds no TLS code and axum is built with `http1` only.

## Goals / Non-Goals

**Goals:**

- A family member on another device logs in with a browser; an app stays logged in across server restarts.
- Losing a phone means revoking one token, not changing a password.
- Nothing about a device's path weakens the browser's protections.

**Non-Goals:** TLS in the binary, the upload interface, the versioned interface, the apps.

## Decisions

Decisions 1 to 8 were made by the user on 2026-11-28; 9 onwards are the leader's and are listed again under "Decided here".

**1. One change holds listening, tokens and the TLS route.** The user chose all three together over splitting them.

**2. `serve` does not terminate TLS; a reverse proxy does.** A certificate a phone accepts needs either a public name with renewals (outbound connections, against the zero-outbound promise) or a private authority installed on each phone; a TLS library in `serve` solves neither. No dependency and no licence question.

**3. Tokens live in `accounts.json`.** A password change and the end of that account's tokens are then one atomic rewrite, a backup cannot restore the two out of step, and `serve` still writes four things.

**4. A device gets its first token with the account's password.** One route, throttled like login. Chosen over a code shown on the page because it is what each family member already knows how to do, and it needs no browser session first. The password is typed once and never kept by the device.

**5. Tokens do not expire and carry their account's rights.** A backup phone that is rarely opened must not fall out silently. `asset.purge` stays refused for everyone.

**6. Plain HTTP is allowed beyond loopback.** The hop from a proxy on another machine is plain HTTP. `serve` says so at start when a named origin is http and not loopback, and the page warns on its login form.

**7. A forwarded address is believed only from a named proxy** (`--trust-proxy`). Without it, behind a proxy every client is the proxy and the throttle locks by login name alone.

**8. The hashing queue is bounded.** design §27.7 left it open; it becomes reachable from the network.

### Listening

- `serve --listen <ip:port>` replaces `--port` for that run (giving both is a usage error). Without `--listen` nothing changes.
- `--origin <scheme://host[:port]>`, repeatable: http or https, no path, query or user. Each one adds its `host[:port]` to the `Host` list and itself to the own-page list. `http://127.0.0.1:<port>` and `http://localhost:<port>` are always in both lists, as today.
- A run is **reachable from elsewhere** when the listen address is not loopback, or when any named origin's host is not a loopback name. The second half matters: `--listen 127.0.0.1:8470 --origin https://photos.example` behind a proxy on the same machine is the likeliest home setup, and it is on the network.
- Refused at start with exit code 2 and a sentence saying why:
  - reachable from elsewhere while no account exists;
  - reachable from elsewhere together with `--no-login`;
  - `--listen` on a non-loopback address with no `--origin` (nothing but loopback names would be answered);
  - `--origin` or `--trust-proxy` without `--listen`; an origin that does not parse.
- The cookie: `Secure` is added wherever the cookie is set or cleared (login, the first administrator's setup, log-out) when the `Origin` of that request is https. Each of those is a change, so it always carries one of the named origins. The cookie keeps its name, `fotela_session_<listening port>`; behind a proxy that is not the port the browser sees, which is harmless (the name only has to differ between two servers on one host).
- The refusal for a foreign `Host` now says "this server is not reached by that name".

### The account document

```json
{
  "v": 1,
  "accounts": [ ... ],
  "devices": [
    {
      "device_id": "<ULID>",
      "account_id": "<ULID>",
      "name": "Anna's iPhone",
      "token": "blake3:<64 hex>",
      "created": "2026-11-28T10:00:00Z"
    }
  ]
}
```

- `devices` comes after `accounts`, is read as empty when absent and **is not written when empty**, so a document without devices is byte for byte what it was and every existing golden test and fixture stands. Each entry keeps unknown keys, like an account.
- An older build reads `devices` as an unknown key and writes it back where it was; it honours no token.
- The token is `fd1_` followed by 64 lower-case hexadecimal characters (32 bytes from `getrandom`). Stored: `blake3:` and the hash of the whole token string. A random 256-bit secret needs no slow hash.
- `Device`'s `Debug` output hides the hash, as `Account`'s hides the password.
- Rules (`fotela-core/src/accounts.rs`, as refusals inside `Ok`, never `Err`): a name is 1 to 64 characters after trimming; an account holds at most 50 devices and the 51st is refused, never traded for the oldest; removing a device needs its id and, unless an administrator or the command line asks, its account.
- Ends: `account_change` drops an account's devices in the same rewrite when it disables the account or sets a new password (the person's own change and an administrator's reset alike). The in-memory document is replaced inside the same `Writer::run` closure, as today, so a token stops with the write.

### Two ways in, never mixed

`Auth::identify` gains the second source, and the guard asks it before the own-page check:

| The request carries | Who it is | Own `Origin` and `X-Fotela-Request` |
|---|---|---|
| `Authorization: Bearer …` and the session cookie | refused, 400 | — |
| `Authorization: Bearer …` | the token's account if it is a known token of an enabled account; otherwise 401. Never `Open`, also under `--no-login` | not required |
| neither, or only the cookie | as today | required for a change, as today |

- An `Authorization` header of another scheme is not a token and is ignored: the request is treated as the third row. A reverse proxy that asks for a password of its own forwards `Authorization: Basic` on every browser request, and the page must keep working behind it.

- "Carries the session cookie" means a cookie of that name is present, valid or not.
- More than one `Bearer` header is refused with 400.
- The route table does not change in kind: what a route needs does not depend on how the caller proved who it is. `auth::decide` is untouched.
- The table gains one column, `from`: `Page` (every route today) or `PageOrDevice`. A `PageOrDevice` route takes a change that has **no `Origin` header at all** without the custom header; a change that has an `Origin` must still be the server's own page. Only the route that issues a token has it. A browser always sends `Origin` on a cross-site POST and cannot send JSON across sites without a preflight this server never grants, and the route stores nothing in the browser. **The JSON body is part of this route's defence**, not a convenience: whatever later moves the body check from the guard to each route (`push-to-server`) must leave it on this one.
- When a device was last used is kept in memory (device id to time) and lost at a restart. Nothing is written on a read.

### Routes

| Route | Needs | From | |
|---|---|---|---|
| `POST /api/devices` | nothing | page or device | `{"login","password","name"}` → 201 `{"token","device_id","account":{…}}`. Sets no cookie. Throttled and hashed exactly as `POST /api/session`: same pair, same permits, same single 401. 409 while no account exists; 409 at the device cap. |
| `GET /api/devices` | session | page | The caller's own devices: id, name, created, last used or null. Never a hash. |
| `DELETE /api/devices/{device_id}` | session | page | 204. A device of another account, or none: 404. With its own token this is how an app logs out. |

Issuing checks the password on a blocking thread and adds the device on the writer thread, and a password change or a disable can land between the two. So the add, inside its `Writer::run` closure, takes the hash that was verified and refuses unless the account is still enabled and its stored hash is still that one; the answer is then the same 401. (The same race was found for sessions, design §27.4.)

Each is a line in `what_each_route_needs_is_exactly_this`. "Session" is met by a token as by a cookie. Administrators get no route to another person's devices: resetting the password ends them all.

### Throttle and queue

- `--trust-proxy <ip>`, repeatable. When the connection's peer is one of them, the throttle's address is the last entry of the last `X-Forwarded-For` header (the one that proxy appended); if that is missing or not an address, the peer. From any other peer the header is ignored.
- At most `login_queue` (32) requests wait for a hashing permit; one more is answered 503 with `Retry-After: 1` and counts as no attempt. Set in tests through `FOTELA_DEBUG_TUNING`.

### Command line and page

- `fotela device list [--login <login>]` and `fotela device revoke <device_id>`, only while no server runs, `--json` as everywhere. No command creates a token: `fotela push` (a later change) will use the route.
- The page: "Devices" beside "Change password", a list with "Revoke" on each line, names put in with `textContent`. The login form shows one line of warning when the page is on http and its host is not a loopback name.
- `serve` prints the listening address and each origin at start, and one line when a non-loopback origin is http.

### TLS

`docs/design.md` gets the route for a home server: a reverse proxy on the same machine or another one, with a certificate from a public authority for a name the family owns, or from a private authority whose root is installed on each phone; `--origin https://<name>` and `--trust-proxy <proxy>`. It is tried once for real with the user's phone and network: Safari over HTTPS (log in, timeline, a video), and a token issued and used with `curl` through the proxy. What was tried and what was not is written down.

## Decided here (not covered in phase 1)

- The exact flags and their refusals; `--listen` and `--port` exclude each other; a non-loopback `--listen` needs an `--origin`.
- `Secure` follows the login request's `Origin`.
- The token's shape (`fd1_` + 64 hex) and `blake3:` in the document; `devices` not written when empty.
- A `Bearer` header never falls back to `Open`; a header of another scheme is ignored.
- "Reachable from elsewhere" includes a loopback listener with a non-loopback origin.
- Adding a device re-checks the verified hash inside the write.
- The `from` column in the route table as the way the one exempt route is declared.
- No administrator routes for other people's devices.
- 503 for a full hashing queue; `X-Forwarded-For`, last entry.
- **A deviation from the agreed shape:** the JSON check stays in the guard for both paths. Every route today takes JSON; moving the body type to each route is done by `push-to-server`, which adds the first route that does not.

## Risks / Trade-offs

- This is the change that exposes a library to a network. It gets its own security review, as `accounts-and-auth` did.
- A password change logs every device of that account out; each person types the new password once per device.
- An older build that changes a password or disables an account leaves `devices` as it found it, so those tokens work again after going back to a newer build. Running an older build on a data directory with devices is not supported; the design doc says so.
- A token on a lost phone is as good as the account until revoked: the "Devices" list has to be easy to find.
- Over plain HTTP a password crosses the network in clear. It is allowed and warned about, not prevented.
- Tests reach a server bound to `0.0.0.0` through loopback with a named `Host`; no test crosses a real network. On the Windows CI machine binding all interfaces has never been done.
- The proxy trial depends on the user's phone and network and cannot be done by an agent.
