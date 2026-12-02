# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Albums

- [ ] 1.1 Album detection and membership; tests for year folders, duplicates across folders, second run

## 2. Import

- [ ] 2.1 `--import`; edited copies

## 3. Real data

- [ ] 3.1 A few hundred files of the full export on a clone, dates checked against `photoTakenTime`; counts only [leader, with the user's go-ahead]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate takeout-albums-and-import --strict` [leader]
