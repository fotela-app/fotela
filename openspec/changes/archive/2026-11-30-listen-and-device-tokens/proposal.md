# Proposal

> The shape was agreed with the user on 2026-11-28 (phase 1 of `/team-build`). The design below it is waiting for the user's approval; briefs are written only after that.

## Why

`accounts-and-auth` built accounts, sessions and grants but left `serve` on 127.0.0.1 (the user's decision, 2026-11-28): nobody on another device can use it yet. The next clients are other browsers in the house and, after the web is usable, iOS and Android apps and `fotela push` (plan D4, D19, section 3.17). A browser session is a same-site cookie held in memory; an app needs a credential that survives a server restart, is not the password, and can be revoked for one device.

## What Changes

- `serve --listen <address>` listens beyond loopback. Every origin the server is reached by is named with `--origin`; the `Host` and own-page checks use that list. It is refused while no account exists, `--no-login` is refused with it, and plain HTTP is allowed (the hop from a reverse proxy is plain HTTP). The session cookie is `Secure` when the login came from an https origin.
- Device tokens. An app or `fotela push` sends a login name, the password and a device name once and gets a token. Only the token's hash is stored, in a new `devices` list inside `meta/system/accounts.json`. A token ends when it is revoked, when its account is disabled, and when its account's password changes; it does not expire.
- A second way in: a request with `Authorization: Bearer <token>` is that token's account, without the `Origin` and `X-Fotela-Request` checks. A request with both a session cookie and `Authorization` is refused.
- The page lists the devices logged in to the person's account and revokes one; `fotela device list` and `fotela device revoke` do the same while no server runs.
- `serve --trust-proxy <address>`: the login throttle believes a forwarded client address only when the connection comes from that address.
- The queue of logins waiting for a hashing permit is bounded.
- TLS: `serve` does not terminate it. A reverse proxy does; the route for a home server is written down and tried with a real phone.

Out of scope:

- TLS inside `serve`; token expiry; tokens limited to a library or to uploading; a code or QR picture shown on the page.
- The upload interface (`push-to-server`), the versioned interface and the changes feed (`app-interface`), the apps (plan P9).
- OIDC or any external identity; share tokens (`share-links`); push notifications.

design.md section 11 (the frozen on-disk format): the account document gains one optional top-level key, `devices`, which its own rules allow (`v` stays 1; a document without devices is written byte for byte as before). The `devices` entries are fixed from this change on.

Standing rules, as decided by the user on 2026-11-28:

- "`serve` listens on 127.0.0.1 only, with no option to listen elsewhere" is replaced by `--listen`.
- "`serve` writes four things only" stands: the tokens are in the account document.
- No new dependency and no new licence.

## Capabilities

### New Capabilities

- `remote-access`: reaching a fotela server from another device, and proving who is asking without a browser session.

### Modified Capabilities

- `write-api`: "Another site cannot write" gains the device path.
- `originals`: the `Host` rule names the configured origins instead of loopback.

The `accounts` capability is still inside the unarchived change `accounts-and-auth`; what this change adds about sessions and tokens ending is written in `remote-access`.

## Impact

- `fotela-protocol/src/accounts.rs`: `DeviceId`, `Device`, `AccountsDoc::devices`, golden test.
- `fotela-core/src/accounts.rs`: adding and removing devices, ending them with a disable or a password change; `tuning.rs`: the queue bound.
- `crates/fotela/src/`: `main.rs` (flags, `fotela device`), `serve.rs` (listening, the table's new column and routes), `auth.rs` (the second identity source), `login.rs`, `throttle.rs`, a new `devices.rs`, the page.
- `crates/fotela/tests/`: `accounts.rs` (the route list), new `listen.rs` and `devices.rs`.
- `Cargo.toml`, `deny.toml`: untouched.
