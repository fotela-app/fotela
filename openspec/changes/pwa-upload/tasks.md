# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Installable

- [ ] 1.1 Manifest, service worker, offline shell, cache rules across logout; CSP change

## 2. Upload

- [ ] 2.1 Queue, chunking, resume, dedupe; the limit notice
- [ ] 2.2 The 300-file test on a real iPhone [the user]

## 3. Touch

- [ ] 3.1 Viewer gestures; a phone performance pass

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate pwa-upload --strict` [leader]
