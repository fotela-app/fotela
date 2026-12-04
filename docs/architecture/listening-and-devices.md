---
title: Listening beyond this computer, and device tokens
status: current
last_reviewed: 2026-12-04
applies_to: [crates/fotela/src/serve.rs, crates/fotela/src/throttle.rs, crates/fotela/src/listening.rs, crates/fotela/src/interim.rs, crates/fotela-core/src/config.rs]
---

# Listening beyond this computer, and device tokens

## 28. Listening beyond this computer, and device tokens

OpenSpec change `listen-and-device-tokens` (2026-11-28), plan §3.17. `serve` can be reached by other devices, and programs that are not browsers, such as a phone app or the planned `fotela push`, have credentials of their own. Four things were decided by the user on 2026-11-28: three items (listening, tokens, how TLS is done) go into one change; **`serve` does no TLS itself** and leaves it to a reverse proxy; tokens are stored in the account document; a device exchanges a **password** for a token the first time (easier than showing a code on the page, since everyone at home already knows how to type a password). The change added no dependency.

### 28.1 Listening and names

- `fotela serve --listen <address:port>`, in place of `--port` (one or the other). Without either it listens where the `[serve]` table of `config.toml` says, else on `127.0.0.1:8470` (28.9).
- `--origin <scheme://host[:port]>` (more than one may be given): the names by which the server is reached must be stated one by one. Only http and https are accepted, with no path; the default ports (80 for http, 443 for https) are removed, as a browser sends them. The `Host` check and the check "accept changes only from our own page" both follow this list; `127.0.0.1:<port>`, `localhost:<port>` and `[::1]:<port>` are always in the list. The parsing is written by hand (`crates/fotela/src/origin.rs`), and the `url` library was not added for it.
- The test for **"other devices can reach it"**: the listen address is not a loopback address of this computer, **or** the host name of one `--origin` is not a loopback name. The second half matters: `--listen 127.0.0.1:8470 --origin https://photos.example` (the reverse proxy on the same machine as fotela) is the most common setup at home, and it is on the network all the same.
- Refused at start (exit code 2, each with one sentence of explanation): listening on a non-loopback address without an `--origin`; reachable and not one account exists; reachable with `--no-login`; `--origin` or `--trust-proxy` without `--listen`; an `--origin` written wrongly. `Listening::check` (`crates/fotela/src/listening.rs`) is the one check of these, for the flags, the saved setting, `fotela listen set` and the page (28.9).
- **Plain HTTP is allowed** (decided by the user): the part from the reverse proxy to fotela is plaintext anyway. When there is a non-loopback http name, start prints one line, and the page's login form shows one line of warning when it is "http and not a loopback name".
- Cookie: when the `Origin` of the request that sets or clears the cookie (login, creating the first administrator, logout) is https, `Secure` is added; otherwise it is not. The name is still `fotela_session_<listen port>`; behind a proxy this is not the port the browser sees, which does no harm (the name only has to differ between two services on the same host). A port changed from the page changes the name, so the page logs in again there (28.9).
- Without `--listen`, the sentence that refuses another `Host` is `this server only answers on localhost`; with it, the sentence is `this server is not reached by that name`.

### 28.2 `devices` in the account document

```json
{
  "v": 1,
  "accounts": [ ... ],
  "devices": [
    {
      "device_id": "<ULID>",
      "account_id": "<ULID>",
      "name": "Anna's iPhone",
      "token": "blake3:<64 hexadecimal characters>",
      "created": "2026-11-28T10:00:00Z"
    }
  ]
}
```

- `devices` comes after `accounts`; when absent it reads as empty, and **when empty it is not written out**, so a document with no devices is byte for byte what it was before devices existed. Each entry, like an account, keeps the keys it does not know. `v` is still 1. **The entries of `devices` are a fixed format.**
- A token is `fd1_` plus 64 lowercase hexadecimal characters (32 bytes from `getrandom`), and appears only once, in the one answer that issues it. What the document stores is `blake3:` plus the BLAKE3 hash of the whole token string; a 256-bit random number does not need a slow hash. The debug output of both `Device` and `NewDevice` hides the hash.
- The rules (`fotela-core/src/accounts.rs`, all refusals inside `Ok`): a device name is 1 to 64 characters after leading and trailing whitespace is removed; an account has at most 50 devices, and the 51st is **refused**, and the oldest is not pushed out (an old phone used for backup being quietly logged out is worse than reporting an error); removing a device needs its id, and when it is not the command line that removes it, the device must also belong to this account.
- **When a token stops working**: it is revoked; the account is disabled; a new password is set for the account (by the person, or reset by an administrator). The last two happen in `account_change` in **the same rewrite** as that change, and the in-memory copy is also replaced in the same `Writer::run` closure, so the token stops together with that write to disk. A token **does not expire**, and its permissions are those of its account (`asset.purge` is still allowed for nobody).
- At issue, the password is verified on a blocking thread and the device is added on the writer thread, and a password change or a disabling may slip in between. So `device_add` carries "the hash that was used for the check just now", and refuses (`NotVerified`) if the account is gone, is disabled, or its hash is no longer that one; the answer is the same as for a wrong password. Sessions had the same race (27.4).
- **An older version of the program** keeps `devices` as a key it does not know, as it is, and accepts no token; when it changes a password or disables an account it does not remove the devices, and when the new version is back those tokens work again. **Running an older version on a data directory that has devices is not supported.**

### 28.3 Two ways in, never mixed

| The request carries | Result |
|---|---|
| `Authorization: Bearer …` **and** the session cookie (the cookie of that name, valid, invalid or empty) | 400 |
| Two or more `Bearer` headers | 400 |
| One `Bearer`, which is a device of an account that is not disabled | that account; `Origin` and `X-Fotela-Request` are not checked |
| One `Bearer`, in any other case | 401, **on every route**, including those that need nothing, under `--no-login`, and when there is no account at all: a `Bearer` never falls back to "anyone may" |
| No `Bearer` | exactly as before |

- An `Authorization` of another scheme (`Basic …`) is not a token and is treated as absent: a reverse proxy that carries a password of its own forwards `Authorization: Basic` with every browser request, and the page must not break because of it.
- Nothing after `Bearer` also counts as one (bad) token. HTTP parsing strips trailing spaces from a line, so `Authorization: Bearer ` reaches the gatekeeper as the six bytes `Bearer`; a first version required a space after `Bearer`, so such a request was treated as "carries no token" and became the administrator under `--no-login` or when there was no account.
- Each route has a body kind in the table: `json`, `file` (the upload routes that carry a file's bytes) or `empty`. Only a `json` route checks `Content-Type`, with a token as with a cookie: anything but `application/json` is 415. Every POST and DELETE route is `json` except `POST /api/v1/libraries/{slug}/uploads` (`file`) and `DELETE /api/v1/uploads/{id}` (`empty`), so a DELETE of a session or a device needs `Content-Type: application/json` too. A request that matches no route is checked as JSON (`refuse_body` in `serve.rs`).
- The route table has a new column `from`: `page` (accepts changes only from its own page or from a device with a token) or `page or device` (also accepts a change with **no `Origin` header at all** and no token). Two routes are the latter: the device login (`POST /api/v1/devices`) and the upload preflight (`OPTIONS /api/v1/libraries/{slug}/uploads`, §30); `what_each_route_needs_is_exactly_this` (`crates/fotela/tests/accounts.rs`) pins which. A browser's cross-site POST always carries `Origin`, and cannot send JSON without a preflight (this server never agrees to a CORS preflight), and the device login does not store anything in the browser either. **The JSON request body is part of the device login's defence**, and must not be loosened.
- `auth::decide` is unchanged and is still called only in `admit`: what a route needs has nothing to do with how the caller proves who they are.
- The time a device was last used is only in memory (device id → time) and is gone at restart; a read request writes nothing to disk.

### 28.4 Routes, command line and page

| Route | Needs | from | |
|---|---|---|---|
| `POST /api/v1/devices` | nothing | page or device | `{"login","password","name"}` → 201 `{"token","device_id","account"}`, no cookie is set. The throttle, the hashing permits and the single 401 are shared with `POST /api/v1/session` (the same count). 409 when there is no account (code `no_account`); 409 when there are 50 (`too_many_devices`); a refused login is 401 `wrong_login`; 400 for a wrong name, answered before the password is looked at and not counted as a password guess |
| `GET /api/v1/devices` | session | page | Its own devices: id, name, creation time, and the last-used time when there is one (left out otherwise). No hash |
| `DELETE /api/v1/devices/{device_id}` | session | page | 204. Someone else's device, one that does not exist, and something that is not an id all give the same 404. An app deleting itself with its own token is a logout |

- A token also satisfies the "session" level. An administrator has no route to see someone else's devices: resetting the password stops them all.
- `fotela device list [--login <login name>]`, `fotela device revoke <device_id>`, usable only while no server runs, both accept `--json`. There is no command to "create a token": a program such as the planned `fotela push` goes through that route.
- Page (§32): a "Devices" page in the settings, from `/api/v1/devices`, with a row per device, each with a "Revoke"; React puts the name into the page as text. A 401 resets every query.

### 28.5 Throttling behind a proxy, and the limit on the queue

- `--trust-proxy <address>` (more than one may be given): when the peer of the connection is one of them, the address used for throttling is the **last entry** of the **last** `X-Forwarded-For` header (that is what this proxy added itself; everything before it can be written by the client); if there is none or it is not an address, the peer is used. This header from any other peer is not looked at. When it is not set, everyone behind the proxy has the proxy's address, and the throttle in effect locks by login name.
- At most 32 logins wait for a hashing permit (`login_queue`, tuned in tests through `FOTELA_DEBUG_TUNING`); any more get 503 and `Retry-After: 1` at once, and it is **not counted as an attempt**.

### 28.6 TLS: left to a reverse proxy

By default the phone app does not speak plaintext HTTP, and a phone accepts a certificate from only two sources: one signed by a public certificate authority for the household's own domain (it needs renewing, which is an outbound connection, and fotela makes zero outbound connections by default), or one from a private certificate authority whose root certificate is installed on every phone. Compiling a TLS library into `serve` solves neither, so it is not done. The way to do it:

```sh
fotela serve --listen 127.0.0.1:8470 --origin https://photos.example --trust-proxy 127.0.0.1
```

The reverse proxy (on the same machine as fotela or another) holds the certificate, forwards `https://photos.example` to the address above, and adds the client's address to `X-Forwarded-For`. When the proxy is on another machine, `--listen` is the LAN address of the fotela machine, and `--trust-proxy` is the address of the proxy. For a tunnel, choose the kind where TLS ends at home (the table in §2 of the plan).

This route was taken once on 2026-11-30, with Tailscale serve as the reverse proxy: see 28.8.

### 28.7 Verification

- Tests added by this change: the protocol (a golden with devices, a document without devices that is byte for byte what it was before, unknown keys, debug output); account storage; `origin.rs`; the gatekeeper's unit tests and in-process tests (`auth.rs`, `serve.rs`); against the real executable, `listen.rs`, `proxy.rs`, `devices.rs`, `device_cli.rs`, `remote.rs`, and more in `accounts.rs` and `page.rs`.
- `accounts.rs` asks every route twice as each of five kinds of person, once with a cookie and once with a token, and the status and body are the same one by one (only `last_used`, `op_id` and `seq` are removed from the body); a token plus a cookie is 400 on every route, and the journal and `accounts.json` are byte for byte unchanged; a made-up token is 401 on every route, under `--no-login` too.
- `remote.rs` starts the server with `--listen 0.0.0.0:0 --origin https://photos.example --trust-proxy 127.0.0.1` and asks through loopback with `Host: photos.example`: browser login (the cookie has `Secure`); device login and then writing one operation; another `Host` with a valid cookie or token is 403; an `Origin` of another site with a cookie is 403 on the write API, the device routes and the login route; every answer (200, 400, 401, 403, 404) carries the security response headers; there is no CORS header at all. After a whole round (browser login, two devices, use, list, revoke, change password, login again, device login with a wrong password), every password, session token and device token is searched for in every file of the data directory and in all the output of the server, and none is found.
- The page of that time was walked through once in headless Chrome on 2026-11-28 (a synthetic data directory): no warning on a loopback address; after login "Devices" lists two devices (the name of one is `<b>tablet</b>`, shown as text as it is and not turned into an element); revoking them one by one empties the list and shows "No device is logged in."; after logout the button disappears; opened over http by a LAN address, the login form shows that line of warning. No page error throughout. The page now is §32; its checks are in §32.5.
- A first version also got these wrong, and each is now fixed: an empty value after `Bearer` was treated as carrying no token (28.3); a failing test in `devices.rs` would print the secret it found; "device does not exist" in `device_cli.rs` checked only the exit code.
- A security review that read the code only (2026-11-28) found nothing "high" or "medium". What it tried, and wrote down why it does not hold: a request carrying the victim's cookie getting around the "own page" check; a page of another site adding `Authorization: Bearer` or `X-Fotela-Request` by itself (both need a preflight, and the server never agrees); falling back to "anyone may" when reachable; a token still working after revoke, password change or disabling; the race between issuing and a password change; seeing or revoking someone else's devices; a token or hash appearing in answers, logs or debug output; forging the throttle address without a trusted proxy; comparing `Host` / `Origin` and DNS rebinding; injecting script through the device name.

### 28.8 What is not done, and what is not verified

- **28.6 was taken once** (2026-11-30): the user's iPhone, Safari, a clone of the acceptance library; `fotela serve --listen 127.0.0.1:8471 --origin https://<tailnet name>:8444 --trust-proxy 127.0.0.1`, with Tailscale serve on the Mac in front (a certificate signed by a public authority, only inside the tailnet, HTTP/2). Measured on the Mac through the proxy: the page 200, the certificate valid, no session 401, reading the library with a token exchanged by `curl` 200, one range of a video 206, a video thumbnail 200; after the user revoked it in "Devices" on the phone, the same token gave 401. The four faults the user reported on the phone are in §32.5. **Not tried**: Caddy on the home LAN with a private certificate authority (the root certificate installed on the phone); the proxy on another machine; Android. In the tests, requests still all come in from loopback.
- TLS in `serve` itself; token expiry; a token that can only upload or that covers only one library; showing a code on the page for the phone to scan; an administrator seeing someone else's devices.
- "A login refused a place in the queue is not counted" is confirmed by reading the code: that 16-thread test proves there is a 503, but it sets the lock threshold to 1000, so it would not lock whether it counts or not.
- A DELETE of a session or a device, with a token too, needs `Content-Type: application/json`, because those routes take JSON (28.3).
- On Windows and Linux this code has run only in CI.
- Firefox was not tried.

### 28.9 The saved setting, and changing it while `serve` runs

OpenSpec `admin-console` (U3, U4, D8), 2026-12-04.

- **Where a setting comes from.** The flags (`--port`, or `--listen` with `--origin` and `--trust-proxy`) for one run; else the `[serve]` table of `config.toml` (`listen`, `origins`, `trust_proxy`); else `127.0.0.1:8470`. A flag always wins, and with one `config.toml` is not read at all, so a flag is the way past a saved setting that locks someone out, or a file that cannot be read. Every source goes through `Listening::check`. A saved setting the check refuses (reachable under `--no-login`, say) stops the start with the reason and "start with --port <n> (this computer only) or --listen to use another for this run".
- **`config.toml`** (`fotela-core/src/config.rs`, `toml` 0.8): written whole and atomically through `put_doc`. The comment at its head and every key this version does not know, in `[serve]` and elsewhere, are kept, in the order of their names; other comments are not. The comment `init` wrote before anything was configurable is replaced at the first save. A port of 0 cannot be saved, as it would be another port at every start; `--port 0` still works for one run.
- **`fotela listen set`** takes the flags of `serve` and saves them, only while no server runs. `fotela listen show [--json]` answers `{"listen", "origins", "trust_proxy", "from": "saved" | "default", "url"}`, where `url` is how this computer reaches it (`127.0.0.1` or `[::1]` for a loopback or every-address listener).
- **`POST /api/admin/listen`** `{"listen", "origins", "trust_proxy", "password"}`, an administrator's route, all four keys needed:
  1. 409 when the setting came from a flag, with a sentence naming the flag; 400 for what `Listening::check` refuses or a body it cannot read; 403 for a wrong password (counted as a login), with no account, and under `--no-login`; 409 while a job runs, as the change holds the job desk (`Jobs::hold`) for its whole length.
  2. The new address is bound while the old one still serves, unless it is the same address (only names or proxies change). A bind that fails is 400 `cannot listen on <address>: <the system's reason>`, and nothing is saved or changed.
  3. The `[serve]` table is saved on the writer thread; whatever goes wrong there is the answer (400 for port 0, 500 for the disk), never the writer's.
  4. One change at a time (a mutex in `listening.rs`: holding the desk does not keep two changes apart). `Reach` is replaced (the `Host` and `Origin` values, the proxies, the cookie's name), and then the new listener is served (`serve::Serving`, one task per listener) and the old one stopped: it takes no more connections, and closes those it accepted once the exchange each is in has ended (axum's graceful shutdown), the one carrying the answer among them. axum sets no idle timer, so a connection kept alive by a browser would otherwise be served at the old address for as long as the browser keeps it. Both happen before the answer is sent, in a task of their own, so a client that goes away leaves no setting saved that the server does not answer to.
  5. 200 `{"origin", "listen", "origins", "trust_proxy"}`. `origin` is where the page goes: where it is, when the server is still reached by that name or the page is on this computer and the server still listens on loopback; else the first named origin; else this computer.
- **Sessions** last through every change but one of the port, since the cookie is named for it.
- **One port, two addresses.** Linux does not let `0.0.0.0:<p>` be bound while `127.0.0.1:<p>` listens, nor the reverse (measured 2026-12-04 in a Debian container: `EADDRINUSE`); macOS does. On Linux, widening or narrowing on the same port is therefore 400 with "… they share port <p> and this system does not let both be listened on at once. Move to another port first, and from there to <address>": two changes get there. Windows has not been tried. The old address is never let go before the new one is bound (D8), which is what keeps a mistake from locking the administrator out.
- **`install.sh`** saves `--port` and `--origin` with `fotela listen set` and starts `serve` with no option, so the page can change the setting; an install from before is converted at its next run ([installing](../guides/installing.md)). The Docker image keeps its flags: a port inside a container means nothing outside it.
- **A setting that binds but cannot be reached** (a firewall, a proxy left pointing at the old port, a wrong name) is undone by starting once with `--port` or `--listen`, which serves for that run, and saving another with `fotela listen set` while the server is stopped. With a flag in force the page shows the values read-only (the route is 409), so the change cannot be made on the page in that run; the page says this before saving.
- Tests: `crates/fotela/tests/listen_setting.rs` against the real binary (`listen set` and `show`; a flag winning, and `config.toml` not read with one; a port changed from the page, the old port closed, a login asked at the new one, a restart keeping it; names and proxies changed with the session living on; a port held by another program and an address the computer does not have, changing nothing; what the page is refused; the same-port widening, one test for Linux and one for macOS); `fotela-core/tests/config.rs`; a connection kept alive on the old address is closed after the move; the unit tests of `listening.rs`.
