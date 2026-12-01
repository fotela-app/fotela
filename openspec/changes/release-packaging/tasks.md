# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Spike

- [ ] 1.1 libheif and ffmpeg bundles on Windows: build, self-check, dependency check [leader]

## 2. Workflow

- [ ] 2.1 Per-target build (the front end built and required), archive, test-as-shipped [leader pushes over ssh]
- [ ] 2.2 Licence list and files

## 3. macOS

- [ ] 3.1 Signing and notarisation with the user's Developer ID [leader, with the user]

## 4. Docs and checks

- [ ] 4.1 Chinese docs: `docs/design.md` (a new section, and the stale lines this change makes wrong), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate release-packaging --strict` [leader]
