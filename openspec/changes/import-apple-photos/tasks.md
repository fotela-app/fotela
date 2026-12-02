# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Files

- [ ] 1.1 Scan and import; bundle-unchanged test on a synthetic bundle

## 2. Database

- [ ] 2.1 Albums, favourites, titles for one schema version; degradation test
- [ ] 2.2 A dry run on the user's library: counts only [leader, with the user]

## 3. Docs and checks

- [ ] 3.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate import-apple-photos --strict` [leader]
