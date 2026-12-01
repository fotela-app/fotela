# Tasks

Grouped as the briefs will be. The tier beside each group is the one expected; brief numbers are added when the briefs are written.

## 1. The account document [leader] (brief 01)

- [x] 1.1 `DeviceId`, `Device` and `AccountsDoc::devices` in `fotela-protocol`: not written when empty, unknown keys kept, `Debug` hides the hash
- [x] 1.2 Golden tests: a document with devices byte for byte; a document without devices unchanged; an older reader keeps `devices`

## 2. Device rules in the core [sonnet] (brief 02; 2.3 is in brief 01)

- [x] 2.1 Add a device (name rule, cap of 50 as a refusal), remove a device (by id, by its account unless an administrator or the command line asks)
- [x] 2.2 Disabling an account and setting a password drop that account's devices in the same rewrite
- [x] 2.3 `login_queue` in the tuning values, settable through `FOTELA_DEBUG_TUNING`

## 3. Listening [sonnet] (brief 03)

- [x] 3.1 `--listen`, `--origin`, `--trust-proxy` in `main.rs`: parsing and the refusals with exit code 2, a loopback listener with a non-loopback origin included
- [x] 3.2 `serve.rs`: bind the address, build the `Host` and origin lists, the new refusal sentence, the lines printed at start
- [x] 3.3 `Secure` on the cookie when the request's `Origin` is https: login, setup and log-out

## 4. The device path in the guard [opus] (brief 04)

- [x] 4.1 `Auth::identify` reads `Authorization: Bearer`: known token of an enabled account, never `Open`; cookie and token together are refused; two tokens are refused; another scheme is ignored
- [x] 4.2 The `from` column in the route table; the guard skips the `Origin` and custom-header checks for a token, and for a `PageOrDevice` route without `Origin`; `fotela debug routes` prints the column
- [x] 4.3 Last use of a device, in memory
- [x] 4.4 Unit and in-process tests: the table of cases above, a cookie never takes the device path

## 5. Device routes [sonnet] (brief 06)

- [x] 5.1 `devices.rs`: `POST /api/devices`, `GET /api/devices`, `DELETE /api/devices/{device_id}`; three table entries; three lines in `what_each_route_needs_is_exactly_this`
- [x] 5.2 Issuing shares the throttle, the permits and the 401 with login; the add re-checks the verified hash and the account inside the `Writer::run` closure, where the in-memory document is replaced too; a test for a password change in between

## 6. Throttle address and queue [sonnet] (brief 05)

- [x] 6.1 The throttle's address from `X-Forwarded-For` when the peer is a trusted proxy
- [x] 6.2 The bounded wait for a hashing permit, 503 with `Retry-After`

## 7. Command line [haiku] (brief 07)

- [x] 7.1 `fotela device list [--login]` and `fotela device revoke <device_id>`, with `--json`, tested against the real binary

## 8. The page [sonnet] (brief 08)

- [x] 8.1 "Devices": list and revoke
- [x] 8.2 The warning on the login form over http on a non-loopback host

## 9. Scenarios against the real binary [sonnet] (brief 09; the listening scenarios are in brief 03, the token scenarios in brief 06)

- [x] 9.1 `tests/listen.rs`: every scenario of the listening requirements, the server bound to all interfaces and reached with a named `Host`
- [x] 9.2 `tests/devices.rs`: every scenario of the token requirements, across a restart; the search of the data directory and the output for every token and password used
- [x] 9.3 Every route of the table as every kind of person, once more with tokens instead of sessions

## 10. Review, the phone, docs and checks [leader] (brief 10)

- [x] 10.1 Security review of the whole diff
- [x] 10.2 With the user: a reverse proxy with a certificate, Safari on a phone, a token through `curl`; what was and was not tried is written down
- [x] 10.3 Chinese docs: `docs/design.md` (a new section, §27.7 and the stale loopback lines), `HANDOFF.md`, the plan's phase line; `CLAUDE.md` (commands, the listening rule, the route-table rule's new column)
- [x] 10.4 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate listen-and-device-tokens --strict`
