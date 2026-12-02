# Tasks

Coarse on purpose: the groups are the shape of the work, and are split into briefs (with tiers) only after the design is approved.

## 1. Export

- [ ] 1.1 `export` for both modes; the no-fotela check; one album taken whole with every contributor's assets in it (plan D23 S3)

## 2. Scrub and schedule

- [ ] 2.1 Sliced verify on a timer; findings; alert hook; scheduled backup

## 3. Upgrade

- [ ] 3.1 Old-binary tests against newer data; written rules

## 4. Proof

- [ ] 4.1 Zero-telemetry test; restore drills, timed, one per mode [leader, with the user]

## 5. Docs and checks

- [ ] 5.1 Docs, in English by `docs/AUTHORING.md`: the docs whose `applies_to` covers what this change touches (a new topic gets a new file under `docs/architecture/` and a line in `docs/README.md`), `HANDOFF.md`, the phase line in `docs/plan.md`, `CLAUDE.md` where commands or rules change [leader]
- [ ] 5.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate export-restore-and-scrub --strict` [leader]
