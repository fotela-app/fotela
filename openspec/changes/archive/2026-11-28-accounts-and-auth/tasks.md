# Tasks

Briefs are in `briefs/`; the tier beside each item is a copy of its card's tag.

## 1. Foundations

- [x] 1.1 `argon2` and `getrandom` in the workspace and in the crates that use them; `cargo deny check` passes with no new licence; `Tuning` values for the Argon2 cost, the throttle and the session lifetime, settable through `FOTELA_DEBUG_TUNING`; `DocScope::System` in the store; axum's `matched-path` [brief 01, leader]
- [x] 1.2 The account document in `fotela-protocol` (`accounts.rs`): types, byte rules, unknown keys kept, `v` above 1 refused; golden byte-for-byte test [brief 01, leader]
- [x] 1.3 Account store in `fotela-core` (`accounts.rs`): load, create, change, grants, the rules of design decision 5, Argon2id hashing and checking with tunable cost; refusals as values; `verify` reports `accounts-unreadable` [brief 02, opus]
- [x] 1.4 `Viewer::library_of(asset_id)` following merge aliases; library ids beside slugs for the guard [brief 03, sonnet; after 01]

## 2. Sessions and guessing

- [x] 2.1 Session table (`session.rs`): tokens, hashes only, idle expiry, caps, revocation by account; tests with a fake clock [brief 04, opus]
- [x] 2.2 Login throttle (`throttle.rs`): delay, lock-out, bounded table; tests with a fake clock [brief 05, opus]

## 3. Server

- [x] 3.1 `fotela account create|list` (`main.rs`), with `--json`; tests against the real binary [brief 06, haiku; after 02]
- [x] 3.2 Route table and the one guard (`auth.rs`, `serve.rs`, the `serve` arm of `main.rs`): the three states, the `--no-login` flag and its start-up line, refusing to start on an unreadable document, 401/404/403, library list filtered, `/api/watch` for administrators, actor `user:<id>`; tests: the walk over the table with no session (accounts made with 3.1), `--no-login`, the truncated document [brief 07, opus; after 02, 03, 04, 06]
- [x] 3.3 Session routes (`login.rs`, added to the table): `GET|POST|DELETE /api/session`, `POST /api/setup`, `POST /api/account/password`; hashing off the writer thread and capped at two; the test harness learns to log in [brief 08, opus; after 05, 07]
- [x] 3.4 Administrator routes (`admin.rs`, added to the table): list, create, change, grants; sessions revoked on disable and reset [brief 09, sonnet; after 08]

## 4. Page

- [x] 4.1 Login form, first-administrator form, the menu (who, change password, log out), back to login on 401 [brief 10, sonnet; after 08]
- [x] 4.2 The "Accounts" page for administrators [brief 11, sonnet; after 09, 10]

## 5. Proof

- [x] 5.1 Every scenario of `accounts` against the real binary: the grant matrix over every route, no password or token in the data directory or the output, the index deleted, the lock-out with tuned numbers [brief 12, sonnet; after 09]
- [x] 5.2 `/security-review` of the whole diff; findings fixed [brief 13, leader]

## 6. Docs and checks

- [x] 6.1 Chinese docs: `docs/design.md` (a new section, section 11's list, the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line; `CLAUDE.md` and `openspec/config.yaml` (the `serve` rule becomes four things, the commands) [brief 13, leader]
- [x] 6.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate accounts-and-auth --strict` [brief 13, leader]
