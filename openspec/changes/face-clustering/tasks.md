# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Before building

- [ ] 1.1 Model accuracy on a labelled real sample, numerically [leader, with the user]
- [ ] 1.2 Operation design and approval [leader]

## 2. Build

- [ ] 2.1 Detection, embedding, constrained clustering; property test for zero violations
- [ ] 2.2 Operations through `apply_record`; `equivalence` [leader]
- [ ] 2.3 Face queue in the review page

## 3. Docs and checks

- [ ] 3.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate face-clustering --strict` [leader]
