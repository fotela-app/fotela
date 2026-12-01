# Tasks

## 1. Tests on every platform

- [x] 1.1 Smoke test: init, create, import, verify, rebuild, one timeline page, one thumbnail (`smoke.rs`) (brief 01, haiku)
- [x] 1.2 The checked-in data directory, `.gitattributes`, and the test that verifies and serves a copy (`fixture.rs`) (brief 02, leader)
- [x] 1.3 A lost original is reported and restored by re-import: already tested on every platform, nothing built (`exit_codes` in `crates/fotela/tests/cli.rs`; `missing_original` in `fotela-core/tests/verify.rs`; `a_missing_or_damaged_original_is_healed_by_importing_it_again` in `fotela-core/tests/import.rs`)

## 2. Tests on one platform

- [x] 2.1 Linux: two names differing only in case (`case.rs`); fix or report what it finds (brief 03, leader)
- [x] 2.2 Windows: long paths, reserved names, trailing dot and space, a locked source file (`windows.rs`); fix or report what it finds (brief 04, leader, on the Windows machine)

## 3. CI and manual

- [x] 3.1 CI step for the release smoke test (brief 05, leader; pushed over ssh)
- [ ] 3.2 ~~Unraid run in the scratch folder, recorded~~ (brief 06: dropped by the user, 2026-11-28; Unraid's file system is listed as untested)

## 4. Docs and checks

- [x] 4.1 Chinese docs: `docs/design.md` (6.2's weak guarantee and the crash-test sentence, 10, 15, a section for what was found), `HANDOFF.md`'s unverified list, `CLAUDE.md` where commands or rules change (brief 07, leader)
- [x] 4.2 `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`, `cargo deny check`, `openspec validate windows-and-linux-verification --strict` (brief 07, leader)
