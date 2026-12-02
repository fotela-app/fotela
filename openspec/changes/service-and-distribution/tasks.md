# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Service

- [ ] 1.1 launchd, systemd user unit, Windows service; install, uninstall, status; tests where CI allows

## 2. Distribution

- [ ] 2.1 Formula, manifest, Docker image; Unraid notes

## 3. Proof

- [ ] 3.1 Timed quick-start on three clean machines [leader, with the user]

## 4. Docs and checks

- [ ] 4.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate service-and-distribution --strict` [leader]
