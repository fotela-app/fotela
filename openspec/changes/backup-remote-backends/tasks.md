# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Backends

- [ ] 1.1 S3-compatible backend against a local fake; ssh backend against a local target

## 2. Encryption

- [ ] 2.1 Encrypt on push, keyed names, encrypted manifest, keyless verify; first-push confirmation

## 3. Restore

- [ ] 3.1 Metadata-first restore; the clean-machine drill, timed [leader, with the user]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate backup-remote-backends --strict` [leader]
