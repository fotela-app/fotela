# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Instance

- [ ] 1.1 `init --encrypted`, strength check, recovery code; unlock state; passphrase change and reset [leader for key handling]

## 2. Database

- [ ] 2.1 SQLCipher behind `encrypted-mode`; three-platform build trial first (risk 13) [leader]

## 3. Hygiene

- [ ] 3.1 Decoder input off disk; core dumps, swap warning, key page locking, log scrubbing; the temp-directory watch test

## 4. Drills

- [ ] 4.1 New-machine restore with passphrase; reset with recovery code [leader]

## 5. Docs and checks

- [ ] 5.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate encrypted-instance --strict` [leader]
