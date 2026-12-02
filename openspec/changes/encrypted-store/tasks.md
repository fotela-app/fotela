# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Format

- [ ] 1.1 Container, key derivation, keyring; vectors and the independent script [leader]
- [ ] 1.2 Tamper tests: reorder, truncate, swap, header

## 2. Store

- [ ] 2.1 `EncryptedStore` for blobs, meta, derived, journal segments; conformance on both in CI
- [ ] 2.2 Disk-search test for plaintext markers

## 3. Review

- [ ] 3.1 External cryptographic review arranged by the user; findings applied before freeze [leader]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate encrypted-store --strict` [leader]
