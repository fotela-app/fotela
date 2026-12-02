# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Measure

- [ ] 1.1 Generator; measurement harness; baseline numbers [leader reads the output]
- [ ] 1.2 Stress run after `serve-write-ops`

## 2. Fix

- [ ] 2.1 One task per missed number, with before and after

## 3. Docs and checks

- [ ] 3.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate p1-scale-acceptance --strict` [leader]
