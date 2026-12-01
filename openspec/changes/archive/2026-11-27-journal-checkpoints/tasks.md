# Tasks

## 1. Measure

- [x] 1.1 Bench at 10^5 and 10^6 records; report; agree the threshold with the user [leader] (brief 01: measured 2026-11-27, 17.3 s and 28.1 s; threshold one minute; nothing built)
- [x] 1.2 Correct design 13.2 either way (brief 01)

## 2. Only if above the threshold

Not built, by decision: both measurements are below the one-minute threshold (the user, 2026-11-27). The item is left unticked because it was not done.

- [ ] 2.1 ~~Checkpoint write at seal, load on rebuild, validation; `equivalence` both ways~~ [leader] (not built)

## 3. Docs and checks

- [x] 3.1 Chinese docs: `docs/design.md` (0.1 item 6, 5.4, 8.2, 13.2, 15 item 7, 23.5), `HANDOFF.md`; the plan has no line naming checkpoints and `CLAUDE.md` no command or rule that changes [leader] (brief 01)
- [x] 3.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate journal-checkpoints --strict` [leader] (brief 01)
