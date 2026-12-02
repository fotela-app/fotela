# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved. `upload-api` must be archived before this change is.

## 1. Client

- [ ] 1.1 The walk, sniffing and pairing rule of `import` usable without an instance
- [ ] 1.2 The HTTP client: TLS, address and redirect rules, the device token and where it is kept
- [ ] 1.3 `fotela push`: ask, send, continue, pair, retry, report; the push-versus-import equality test

## 2. Server, encrypted mode (after `encrypted-store` and `encrypted-instance`)

- [ ] 2.1 Encrypted upload staging, bytes and state, with resumption and crash cases; the sweep after unlock

## 3. Review

- [ ] 3.1 Security review: the client's credentials and TLS; encrypted staging [leader]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate push-to-server --strict` [leader]
