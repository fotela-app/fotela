# Design

## Context

CI runs macOS, Linux x86_64 and Windows on the user's own machines (the Windows leg is a virtual machine) and `cargo deny`; it runs every test binary even after one fails. Directory flushing is the one place fotela's code differs by platform (`fotela-store/src/fsutil.rs`: nothing is flushed on Windows).

Found while reviewing (2026-11-28):

- `a_whole_session` in `crates/fotela/tests/cli.rs` already runs init, import, verify and rebuild against the debug binary on all three systems. It serves nothing, and no release build is ever run.
- Windows code cannot be compiled from the development Mac (the C dependencies need Microsoft's assembler), so a Windows test is only ever run on the Windows machine.
- Import groups source files by folder and lower-cased file stem (`import.rs`, for pairing a Live Photo's halves). `A.JPG` and `a.jpg` in one folder are therefore one unit. Whether both still become assets has never been tested.
- design 6.2 says the crash tests "allow" the weak outcome on Windows. `crash.rs` has no such allowance, and needs none: killing a process loses no directory entry.
- Not run, from reading only: a name ending in a dot or space may open another file on Windows (Win32 strips them), and SQLite may refuse a data directory deeper than 260 characters.

## Goals / Non-Goals

**Goals:**

- Windows problems are found by tests, not by the first family member on Windows.
- HANDOFF's "unverified" list for platforms gets shorter, with evidence.

**Non-Goals:**

- Decoder bundles for Windows and x86_64 (`release-packaging`).
- Power-loss behaviour (cannot be tested in CI; stays listed as unverified).
- A `platform` abstraction crate unless the tests show the need.

## Decisions

**1. Tests are cfg-gated, not skipped at run time**, so a skip cannot read as a pass. Windows cases are `#[cfg(windows)]`, the case test `#[cfg(target_os = "linux")]`.

**2. The smoke test is an ordinary test (`smoke.rs`), and CI runs it twice**: with everything else (debug), and once more as `cargo test --release -p fotela --test smoke`. A separate script would be a second harness to keep working on three shells.

**3. Cross-system reading is tested with a checked-in data directory** (the user, 2026-11-28): `crates/fotela/tests/fixtures/plain-v1/`, synthetic, made once on macOS by the real binary, with a few journal records. A new `.gitattributes` marks it binary. The test copies it to a temp folder first: `verify` and `serve` take locks and `serve` writes `derived/`. `db/` and `derived/` are not checked in, so each system also rebuilds the index from another system's truth files.

**4. The weak guarantee is documented, not tested.** It needs a power cut. What is already tested on every platform (`exit_codes` in `cli.rs`, and two tests in `fotela-core`) is what the guarantee leans on: an original gone while its sidecar stays is reported by `verify` and restored by importing the same file again (6.2 step 2b). The sentence about the crash tests is corrected.

**5. The case test runs on Linux**, where two such names can exist. On Windows they cannot without an administrator's switch, so the spec no longer names Windows there.

**6. What a new test finds** (the user, 2026-11-28): a small fix inside fotela's own code, clear of the on-disk format, goes into this change. Anything larger becomes a refusal with a clear message plus a documented limit, and is shown to the user before it is built.

**7. Windows work is done on the Windows machine directly** (the user gives access, 2026-11-28), not only through CI rounds. Those briefs are leader tier: no other agent can compile them.

**8. No Unraid run** (the user, 2026-11-28). In a container it would be the same Linux that CI runs; the one new thing is the file system under a mounted share (Unraid's merged FUSE layer), and the library is not going to live there for now. HANDOFF lists that file system as untested.

## Open Questions

None. The Windows machine is VM 200 `win-ci` on the user's Proxmox host, reached through the guest agent; work there stays in `C:\fotela-dev`.
