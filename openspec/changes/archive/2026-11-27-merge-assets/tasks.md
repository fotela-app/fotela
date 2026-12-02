# Tasks

Brief numbers are in brackets; the briefs are in `briefs/`. Items marked [leader] without a brief number are the leader's own work in phase 5.

## 1. Merge

- [x] 1.1 The action: `.merging` marker, kept sidecar then stub, index rebuilt, recovery rolls forward, failpoints, `verify` warning; `equivalence` gains a merge step [brief 04, leader]
- [x] 1.2 `fotela merge` command [brief 05]
- [x] 1.3 `crash.rs` cases at every merge failpoint [brief 06, leader]
- [x] 1.4 The long `equivalence` run (~14 min) on the final code [leader]

## 2. Pairing

- [x] 2.1 `exif.content_identifier` in sidecar v1, golden test [brief 01, leader]
- [x] 2.2 Content identifier from pictures (Apple MakerNote) and MOV [brief 02]
- [x] 2.3 `EXTRACTOR_VERSION` 3, the `reextract` rule for it, the identifier in the index (`SCHEMA_VERSION` 2) [brief 03, leader]
- [x] 2.4 `repair --pair-live-photos` [brief 07]
- [x] 2.5 On a clone of the acceptance library, numerically: how many pictures and videos get an identifier, how many pairs the repair finds, `verify --full` clean after `--apply` [leader]

## 3. Playing

- [x] 3.1 `?role=` on `/o/`; lookups follow aliases [brief 08]
- [x] 3.2 The timeline says which assets have a video half; the page plays it [brief 09]
- [x] 3.3 End to end after a real merge: the absorbed id opens, the video half plays (headless browser on a synthetic library) [leader]

## 4. Docs and checks

- [x] 4.1 Chinese docs: `docs/design.md` (a new section; 5.3's "the merge itself comes in P1", 13.1 and 19.4 made current), `HANDOFF.md`, the plan's phase line, `CLAUDE.md` (the commands, the sidecar rule, `.merging`) [leader]
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate merge-assets --strict` [leader]
