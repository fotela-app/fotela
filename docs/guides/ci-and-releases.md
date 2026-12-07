---
title: CI and releases
status: current
last_reviewed: 2026-12-07
applies_to: [.github/workflows/ci.yml, .github/workflows/release.yml, scripts/ci-changes.sh, scripts/ci-tested.sh, scripts/package-release.sh, scripts/check-release.py, docker/Dockerfile]
---

# CI and releases

Locally only macOS (arm64) and Linux (arm64, in a container) have ever been built by hand. Everything else is built and tested by CI (`.github/workflows/ci.yml`) on GitHub's hosted runners, never on a self-hosted one, since pull requests from anyone run there. The remote is `origin`, a public GitHub repository whose history starts at one root commit (the earlier history is kept in a private archive repository).

**When it runs.** On every pull request (opened, pushed to, reopened; a newer push, or closing it, cancels its run) and on pushes to `main` (runs on `main` are never cancelled). A branch pushed without a pull request gets no run. A weekly run (Monday) and runs started by hand test everything whatever changed. A merge to `main` with exactly the files its pull request passed with is not tested again (`scripts/ci-tested.sh`).

**What runs.** `scripts/ci-changes.sh` decides from the names of the files touched: nothing for documents and OpenSpec; the page's checks and one Linux leg (`page`) for `web/` alone; everything otherwise (a file of a kind the script does not know runs everything, and so does an empty list). The page is built and checked once (`web` job), and the test legs embed that build. The `test` job runs on `ubuntu-24.04`, `macos-15` and `windows-2025`: `cargo fmt --check`, clippy with `-D warnings`, `cargo test --workspace --no-fail-fast` (every test binary runs even after one fails) with restic from `scripts/fetch-restic.sh` (`FOTELA_TEST_BACKUP=works`) and the RAW helper (`FOTELA_TEST_RAW=works`), then `cargo test --release -p fotela --test smoke`, the only CI step that runs a release build, and on Linux the page's walk in a real browser, with YuNet and SFace fetched beside `fotela-faces` by `scripts/fetch-face-models.sh` (EdgeFace is not fetched, and the walk does not need it). `cargo deny` runs on Linux. cargo's dependencies are cached with `Swatinem/rust-cache`, saved from `main` only.

**What CI does not prove.** CI has no HEIC decoder, so the HEIC tests there prove nothing. `#[cfg(windows)]` tests (`crates/fotela/tests/windows.rs`) run only on the Windows leg, since Windows code cannot be compiled on the Mac (the C dependencies need Microsoft's assembler), and `crates/fotela/tests/case.rs` only on Linux; design §25 says what they found. The lock file is opened for reading as well as appending because Windows refuses to lock a file opened only for appending. The NFS tests (`crates/fotela/tests/nfs.rs`) are not run by CI; `scripts/test-nfs.sh` runs them by hand on Linux.

Releases are made by `.github/workflows/release.yml`: a tag `v<version>` equal to the `Cargo.toml` version builds the three archives on hosted runners (Linux on Ubuntu 22.04 for its glibc, macOS for 13.0 and later), checks each as shipped, runs the workspace tests with the shipped helpers (`FOTELA_TEST_*=works`), and makes a **draft** release with `SHA256SUMS`. `check-release.py` also starts the unpacked fotela through a symbolic link, as `install.sh` installs it, and requires every helper to be the included one. The `image` job unpacks the two Linux archives onto `debian:trixie-slim` (`docker/Dockerfile`; nothing is compiled), checks the amd64 image as a person would run it (the helpers are the included ones, the page answers, `docker stop` ends it without SIGKILL), builds both platforms, and on a tag pushes `ghcr.io/fotela-app/fotela:<version>` and, unless it is a prerelease, `:latest` ([Installing fotela](installing.md)). Run by hand, or by a pull request touching the packaging, it is a rehearsal that uploads nothing. macOS archives are ad-hoc signed only (no Developer ID yet); there is no Windows or macOS x86_64 archive yet, and no list of the Rust crates' licences inside the archive (OpenSpec `release-packaging`).

Locally, after a release build and the three helper scripts in [Running fotela](running-fotela.md):

```sh
scripts/package-release.sh <version> macos-arm64 dist --bundles target/release   # the folder and .tar.gz that ship (linux-x86_64, linux-arm64, macos-arm64)
python3 -I scripts/check-release.py dist/fotela-<version>-macos-arm64.tar.gz <version>   # unpack it and use it as a person would: every helper must be "(included)"
```
