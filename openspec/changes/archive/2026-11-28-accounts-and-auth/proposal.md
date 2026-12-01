# Proposal

> First written 2026-11-26 as a sketch. Rewritten 2026-11-28 after the user settled its open questions in `/team-build accounts-and-auth`; the decisions and who made them are in `design.md`.

## Why

`fotela serve` has no notion of a person: whoever reaches the page sees every library and may change all of them. The plan's goal is a library a family uses (plan 3.16, P1): local accounts, sessions, two roles, permissions per library. Sharing, upload from a phone and a server reachable from other devices all wait on this. The user sized it for an extended family of 10 to 30 people.

This change builds accounts, login and grants **on the loopback interface only**. Listening beyond loopback is a separate later change (the user's decision), so nothing here exposes a library to a network; it makes the server ready to be exposed.

## What Changes

- Local accounts: login name, display name, role (administrator or member), an Argon2id password hash, a disabled switch; per-library grants of owner, writer or reader.
- Accounts are truth, not cache: one versioned document, `meta/system/accounts.json`, rewritten whole through `MetaStore::put_doc`. It is not in the index, so the index schema does not change.
- **`serve` writes a fourth thing**: that document, on the writer thread. The standing rule "`serve` writes three things only" becomes four.
- Sessions are server-side and in memory only: a random token in an `HttpOnly`, `SameSite=Strict` cookie, 30 days idle, gone on restart, revoked when the password changes or the account is disabled.
- While no account exists `serve` behaves exactly as today and the page offers to create the first administrator. Once an account exists every route except the page's static files and login needs a session, on loopback too.
- `fotela serve --no-login`: for that run a request without a session is the administrator. It is the way back in after a lost administrator password.
- One guard in front of every route: no session 401, no grant on the library 404 (thumbnails and originals included, through the asset's library), a reader who writes 403, administrator-only routes 403 for members.
- The write route records `user:<account_id>` as the actor.
- Account management in the browser: log in, log out, change one's own password; administrators list, create, disable accounts, reset passwords and set grants.
- `fotela account create|list` while no server runs.
- Guessing is slowed: a growing delay, then a 15-minute lock-out for a pair of address and login name after 20 failures; at most two password hashes at a time.

Out of scope:

- `serve --listen` and everything that goes with it (configured `Host` and `Origin`, the `Secure` cookie, TLS, trusted proxies). A later change; it must refuse `--no-login` beyond loopback.
- OIDC or any external identity.
- Share tokens (`share-links`), per-album permissions, groups of accounts.
- The audit log under `meta/audit/`.
- Creating libraries in the browser; deleting an account (it is disabled instead, so journal actors keep a name).
- Self-registration.

design.md section 11 (the frozen on-disk format): not touched. The account document is a new file outside sidecars and journals; this change adds it to the list of formats that are fixed from then on.

Decided by the user on 2026-11-28 (standing rules this comes near):

- `serve` may write the account document (the fourth thing).
- New dependencies `argon2` (MIT OR Apache-2.0) and `getrandom` as a direct dependency; `cargo deny check` must pass without a new licence, otherwise the user is asked again.
- The session, login and guard briefs are implemented and reviewed at the `opus` tier.

## Capabilities

### New Capabilities

- `accounts`: who may use a fotela server, and what each person may see and change.

### Modified Capabilities

- `write-api`: "An operation sent to the server is recorded exactly as the command line would record it" names the actor `web`; with a session the actor is the account.

## Impact

- `fotela-protocol`: the account document format (new, versioned, golden test).
- `fotela-core`: account store and password hashing (`accounts.rs`), `verify` reads the document, `Viewer` can name an asset's library.
- `crates/fotela/src/`: `session.rs`, `throttle.rs`, `auth.rs`, `login.rs`, `admin.rs`, `serve.rs`, `main.rs`, `web/`.
- `Cargo.toml`, `Cargo.lock`: `argon2`, `getrandom`.
- `CLAUDE.md`, `HANDOFF.md`, `docs/design.md`, the plan: the `serve` rule, a new design section.
