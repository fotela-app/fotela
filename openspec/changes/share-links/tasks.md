# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Shares

- [ ] 1.1 Format decision with the user; create, list, revoke; token hashing [leader for formats]

## 2. Serving

- [ ] 2.1 Share listener and allow-listed router; page; cache headers; password and limits; a test that probes every management route on the share port

## 3. Audit and review

- [ ] 3.1 Audit records and a query; security review [leader]

## 4. Docs and checks

- [ ] 4.1 Chinese docs: `docs/design.md` (a new section, and the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate share-links --strict` [leader]
