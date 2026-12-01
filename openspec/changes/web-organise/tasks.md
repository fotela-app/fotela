# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Server

- [ ] 1.1 Batch route; album, tag and favourite timelines; tests

## 2. Page

- [ ] 2.1 Selection, bar, batch actions, progress and failure report
- [ ] 2.2 Albums, tags, favourites, details and edit
- [ ] 2.3 Headless walk of a 5,000 batch with a forced retry

## 3. Docs and checks

- [ ] 3.1 Chinese docs: `docs/design.md` (a new section, and the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` where commands or rules change [leader]
- [ ] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate web-organise --strict` [leader]
