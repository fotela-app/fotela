---
title: CI and releases
status: current
last_reviewed: 2026-12-30
applies_to: [.github/workflows/ci.yml, .config/nextest.toml, .github/workflows/release.yml, scripts/ci-changes.sh, scripts/ci-tested.sh, scripts/release-tested.sh, scripts/test-shipped.sh, scripts/restic-for-tests.sh, scripts/restic-for-tests.py, scripts/package-release.sh, scripts/check-release.py, scripts/crate-licences.py, scripts/build-mac-app.sh, scripts/mac-update-manifest.py, docker/Dockerfile, scripts/build-search-pack.sh, scripts/search-pack/pins.sh, scripts/build-places.sh, scripts/build-landmarks.sh, scripts/places/pins.sh, .github/codeql/codeql-config.yml]
---

# CI and releases

Locally only macOS (arm64) and Linux (arm64, in a container) have ever been built by hand. Everything else is built and tested by CI (`.github/workflows/ci.yml`) on GitHub's hosted runners, never on a self-hosted one, since pull requests from anyone run there. The remote is `origin`, a public GitHub repository whose history starts at one root commit (the earlier history is kept in a private archive repository).

**When it runs.** On every pull request (opened, pushed to, reopened; a newer push, or closing it, cancels its run) and on pushes to `main` (runs on `main` are never cancelled). A branch pushed without a pull request gets no run. A weekly run (Monday) and runs started by hand test everything whatever changed. A merge to `main` with exactly the files its pull request passed with is not tested again (`scripts/ci-tested.sh`).

**What runs.** `scripts/ci-changes.sh` decides from the names of the files touched: nothing for documents and OpenSpec; the page's checks and the `walk` legs with the binary's page tests (`--test page --test embedding`) for `web/` alone; only `cargo deny` for the Mac app (`apps/mac/`) alone; nothing for `docker/` and `scripts/test-container.sh`, which `release.yml` tries on an image; everything otherwise (a file of a kind the script does not know runs everything, and so does an empty list). The page is built and checked once (`web` job), and the test legs embed that build. The legs run side by side, so a run takes as long as its slowest leg. The `test` job runs on Linux every time, `ubuntu-24.04` (x86_64) and `ubuntu-24.04-arm` (arm64, what the Docker image runs on an ARM server and on a Mac with Apple silicon). `macos-15` and `windows-2025` are tested weekly and in runs started by hand, in two halves on two runners each (the slower runners; the `platforms` step of the `changes` job lists the legs): fotela has no Windows release, and a release needs one run of everything on its code (below). Each leg runs `cargo fmt --check` and clippy with `-D warnings` (on Linux x86_64 and the first half of each), then the tests with [cargo-nextest](https://nexte.st) (`cargo nextest run --workspace --profile ci`), which runs the tests of every test program at once, each in a process of its own, where `cargo test` runs one program after another. Each crate's integration tests are one test program (`tests/integration.rs`, in `docs/guides/testing.md`), so that the crate's dependencies are linked once rather than once a file. The `ci` profile in `.config/nextest.toml` runs every test even after one fails and stops a test still running after ten minutes. The tests that time how fast the server answers (a page write during a scan or a backup, the lease tests) run alone there (`threads-required = "num-test-threads"`), since beside the heavy tests one write took 1.25 s of the second it is allowed. On Linux twelve tests run at once on the four processors (`NEXTEST_TEST_THREADS`), because most of a test's time is waiting. The halves are nextest's `--partition count:1/2` and `count:2/2`: the tests of each program dealt out in turn, together every test once. The third Linux leg, `linux encrypted`, runs nextest's profile `encrypted` (the tests that hold on an encrypted data directory, on one) and the release build's smoke test, beside the full run rather than after it. The tests run with restic from `scripts/fetch-restic.sh` (`FOTELA_TEST_BACKUP=works`), the RAW helper (`FOTELA_TEST_RAW=works`) and the photo worker (`FOTELA_TEST_WORKER=works`). On Linux `scripts/restic-for-tests.sh` puts a stand-in for one command in front of that restic: `init` writes the repository restic would, with a key that costs nothing to derive, and everything else is the real program. restic derives its key at every run, half a second of processor time each, which was more than half the time of all the tests. The real `init` runs in the walks' backup, on macOS and Windows weekly, and in every release. nextest does not run doc tests, so Linux also runs `cargo test --doc --workspace`. Then `cargo test --release -p fotela --test smoke`, the only CI step that runs a release build (on `linux encrypted` and the second half of each). Each of the two `walk` legs builds fotela, `fotela-raw` and `fotela-faces` (debug), fetches YuNet and SFace beside `fotela-faces` with `scripts/fetch-face-models.sh` (EdgeFace is not fetched, and the walk does not need it), and walks the page in a real browser, beside the tests rather than after them: one leg the two longest walks (`--only timeline,faces`), the other every other one (`--except timeline,faces`), so that a walk added later is walked. `walk/run.ts` refuses a name that is no walk. `cargo deny` runs on Linux, twice with the one `deny.toml`: for the workspace, and for the Mac app's own workspace as built for macOS (`cargo deny --manifest-path apps/mac/Cargo.toml --target aarch64-apple-darwin check`, whose six exceptions are in [the Mac app](../architecture/mac-app.md#licences)). No CI job builds or tests the Mac app: it is built with `scripts/build-mac-app.sh` and tested with `cargo test` in `apps/mac`, on a Mac, by hand ([installing](installing.md#the-mac-app)). cargo's dependencies are cached with `Swatinem/rust-cache`, saved from `main` only.

**The code scan.** GitHub's code scanning (CodeQL) runs by its default setup, with no workflow of ours. The repository property `github-codeql-config-file` names `.github/codeql/codeql-config.yml`, which leaves out every `tests/` folder: tests are full of made-up passwords and keys, which it reports as real ones. Tests that sit inside a source file are still scanned.

**What CI does not prove.** CI has no HEIC decoder, so the HEIC tests there prove nothing. `#[cfg(windows)]` tests (`crates/fotela/tests/windows.rs`) run only on the Windows legs, so weekly, since Windows code cannot be compiled on the Mac (the C dependencies need Microsoft's assembler), and `crates/fotela/tests/case.rs` only on Linux; design §25 says what they found. The lock file is opened for reading as well as appending because Windows refuses to lock a file opened only for appending. The NFS tests (`crates/fotela/tests/nfs.rs`) are not run by CI; `scripts/test-nfs.sh` runs them by hand on Linux.

**Before a tag**, everything has to have passed on the code it names, on Linux, macOS and Windows:

```sh
gh workflow run ci.yml --ref main
```

`release.yml` asks for it first (`scripts/release-tested.sh`) and stops without it. The run counts for its own commit and for one right after it that
changes only fotela's version number, as a candidate's tag does. The weekly run counts as well. A run in which a test was skipped does
not. When the tag came too early, let the full run pass and then run the stopped release again.

Which number a release takes is in [version numbers](../reference/versions.md). Releases are made by `.github/workflows/release.yml`: a tag `v<version>` equal to the `Cargo.toml` version builds the three archives on hosted runners (Linux on Ubuntu 22.04 for its glibc, macOS for 13.0 and later). Each archive holds the search helper `fotela-search` (no model: an administrator installs one, or it runs on another computer with `serve --listen`, which the Docker image can do too), the photo worker `fotela-worker` (the Linux archives only: [installing](installing.md#photo-workers)), the face helper and its models, YuNet and SFace, fetched when the release is built and cached under a key made from `scripts/face-models/pins.sh` and the fetch script; never EdgeFace. The job checks each archive as shipped, runs the tests of the shipped helpers with them (`scripts/test-shipped.sh`; the `shipped` profile in `.config/nextest.toml` says which, and every one that needs a decoder or a face model is among them), and makes a **draft** release with `SHA256SUMS`. `check-release.py` also starts the unpacked fotela through a symbolic link, as `install.sh` installs it, and requires every helper to be the included one. The `image` job unpacks the two Linux archives onto `debian:trixie-slim` (`docker/Dockerfile`; nothing is compiled), checks the amd64 image as a person would run it (the helpers are the included ones, `faces status` reports SFace working, the page answers, `docker stop` ends it without SIGKILL), builds both platforms, and on a tag pushes `ghcr.io/fotela-app/fotela:<version>` ([Installing fotela](installing.md)). It waits for the Linux archives only. Once the macOS archive has passed too, `image-labels.yml` moves the labels: `:latest` to a finished release, `:rc` to a release candidate or a finished release, and neither back to an older version (`scripts/image-labels.sh`). The same by hand, for a version that is pushed: `gh workflow run image-labels.yml --ref main -f version=<version>`. The draft release waits for all three archives. Run by hand, or by a pull request touching the packaging, it is a rehearsal that uploads nothing; a pull request that touches only the image's own files (`docker/`, `scripts/test-container.sh`) builds the Linux archives and the image and tries that, without macOS and without the helpers' tests. `licenses/rust-crates.txt` in each archive holds the licence texts of the Rust crates compiled into its programs and of Rust's standard library, written by `scripts/crate-licences.py` from the crates as downloaded; a crate with no text it can use stops the build. macOS archives are ad-hoc signed only: `install.sh` downloads with curl, which macOS does not quarantine, but an archive downloaded with a browser is stopped the first time it is opened. There is no macOS x86_64 archive yet and no Windows release (since 2026-12-11 none is planned: on Windows fotela runs in Docker).

The Docker image is made from the two Linux archives, and before it is pushed `scripts/test-container.sh` starts the
x86_64 one in every way a person can ([installing](installing.md#docker)). The same by hand: `scripts/test-container.sh <image>`.

Locally, after a release build and the three helper scripts in [Running fotela](running-fotela.md):

```sh
scripts/package-release.sh <version> macos-arm64 dist --bundles target/release   # the folder and .tar.gz that ship (linux-x86_64, linux-arm64, macos-arm64)
python3 -I scripts/check-release.py dist/fotela-<version>-macos-arm64.tar.gz <version>   # unpack it and use it as a person would: every helper must be "(included)"
```

## The search model's release

The search models are not in fotela's release archives: `fotela-search` downloads each from
releases of their own (the names in `scripts/search-pack/pins.sh`, the addresses in
`crates/fotela-search/src/pack.rs`): `search-eg2-1` for EmbeddingGemma 2, and `search-eg2q8-1` for the two
files of its 8-bit form that differ; `words.f32` and `tokenizer.json` are the same and come from
`search-eg2-1`, which therefore stays. A maintainer makes a release once per pack, by hand: build the packs
with `scripts/build-search-pack.sh <dir>` (it checks every file against the pins), then upload the
files the helper downloads (for `eg2` `vision_encoder.onnx`, `vision_encoder.onnx_data`,
`backbone.onnx`, `words.f32`, `tokenizer.json`; for `eg2q8` `vision.q8.nnef.tar` and
`backbone.q8.nnef.tar`; the licence and notice are written by the helper itself) as a **pre-release**:

```sh
gh release create search-eg2-1 --repo fotela-app/fotela --prerelease --title "Search model: EmbeddingGemma 2 (eg2-1)" --notes "..." <dir>/eg2/{vision_encoder.onnx,vision_encoder.onnx_data,backbone.onnx,words.f32,tokenizer.json}
gh release create search-eg2q8-1 --repo fotela-app/fotela --prerelease --title "Search model: EmbeddingGemma 2, 8-bit (eg2q8-1)" --notes "..." <dir>/eg2q8/{vision.q8.nnef.tar,backbone.q8.nnef.tar}
```

A pre-release is never GitHub's "latest", which `install.sh` follows to find fotela's newest
version. Then `FOTELA_TEST_DOWNLOAD=works` and `fotela-search download --models <empty dir> eg2q8`
check it end to end. A release, once published, is not changed: a new pack is a new release.

## The border file's release

The border file of [place names](../architecture/place-names.md) is not in fotela's release
archives: `serve` downloads it from a release of its own, tag `places-<id>`, when an administrator
asks. A maintainer makes one by hand, and publishes it only after the project's owner says so.
Build the file with `scripts/build-places.sh <dir>`, keep the extract, and upload the gzipped file
as a **pre-release**, so that it is never GitHub's "latest":

```sh
gh release create places-<id> --repo fotela-app/fotela --prerelease --title "Place names: borders <id>" --notes "..." <dir>/places-<id>.db.gz
```

Then paste the lines the script printed into `known`
(`crates/fotela-core/src/places.rs`). A release, once published, is not changed: a new file gets a
new id and a release of its own.

The landmark file goes the same way: `scripts/build-landmarks.sh <dir>`, the tag and the file named
by its id (`landmarks-<release>.<n>`), and the lines into `known` in
`crates/fotela-core/src/landmarks.rs`. Put the text of `scripts/places/landmark-notices.txt` in the
release as a file, because the sources of the sights ask for their notices to go with the data.

## The face model's release

EdgeFace is not in fotela's release archives either: `serve` downloads it when an administrator
chooses it ([faces](../architecture/faces.md#the-servers-model)), from the **pre-release**
`face-edgeface-1`, which holds `edgeface_base.onnx.gz` and the notice. It was published on
2027-01-01, and is not changed. A new file gets a new tag and a release of its own, once the
project's owner says so; its address, size and SHA-256 then go into `faces::published`
(`crates/fotela-core/src/faces/mod.rs`) and `scripts/face-models/pins.sh`.

## The Mac app

The release workflow does not build the Mac app. On an Apple silicon Mac, at the release's tag:

```sh
export APPLE_SIGNING_IDENTITY="Developer ID Application: <name> (<team>)"    # security find-identity -v -p codesigning
export APPLE_API_KEY=<key id> APPLE_API_ISSUER=<issuer id> APPLE_API_KEY_PATH=<the .p8 file's path>
TAURI_SIGNING_PRIVATE_KEY=<the key file's path> sh scripts/build-mac-app.sh <version>
```

With a Developer ID the script signs every program in the app, has Apple notarise the app and the
disk image, staples both and asks Gatekeeper about them; it stops when any of that fails. The API
key is an App Store Connect team key. Without `APPLE_SIGNING_IDENTITY` the app is signed ad hoc,
which is for trying it on the Mac that built it, not for a release.

The version must be the one in `Cargo.toml` (a suffix such as `-beta.1` aside), or the script
stops: the app's version, shown by **About fotela** and compared by updates, is the fotela it
carries.

Attach `Fotela_<version>_aarch64.dmg`, `Fotela.app.tar.gz` and `latest.json` to the draft before
publishing it. **Every release marked latest needs `latest.json`**: installed apps read it from the
latest release, and without it every check for updates fails with a sentence.

The update key was made once, by the maintainer (2026-12-18), with
`cargo tauri signer generate -w <path outside the repository>`. Its public half is `pubkey`
in `apps/mac/tauri.conf.json`. Keep the private half, and a copy of it, out of the repository: what
happens when it is lost is in [the Mac app](../architecture/mac-app.md#updating).
