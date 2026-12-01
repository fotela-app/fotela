# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Decide

- [ ] 1.1 Runtime, model, licences, package size: a written comparison for the user [leader]

## 2. Build

- [ ] 2.1 Inference with self-check; indexing; clear; search route and page; tests on synthetic pictures

## 3. Check

- [ ] 3.1 Index the acceptance library: counts, time and memory only [leader]

## 4. Docs and checks

- [ ] 4.1 Chinese docs: `docs/design.md` (a new section, and the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate semantic-search --strict` [leader]
