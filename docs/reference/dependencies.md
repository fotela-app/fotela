---
title: Dependencies
status: current
last_reviewed: 2026-12-30
applies_to: [Cargo.toml, deny.toml, third_party/libsqlite3-sys/]
---

# Dependencies

## 9. Dependencies

The licence allow-list is `deny.toml` at the root of the repository, and CI checks every
dependency against it with `cargo deny check`. P0's dependencies were first checked with
`cargo-deny` on 2026-11-25. The candidates of phases not built yet are in the second table.

**In use** (the direct dependencies in the crates' `Cargo.toml`; versions are in the workspace
`Cargo.toml`)

| Purpose | crate | Used by | Licence |
|---|---|---|---|
| SQLite | `rusqlite` (`bundled`, which compiles SQLite in); what it compiles is SQLite3 Multiple Ciphers, see [the index](../architecture/index.md#71-one-database-file) | index, core | MIT; `sqlite3mc-src`, the C source: MIT AND CC0-1.0 AND Unlicense AND (CC0-1.0 OR Apache-2.0), and inside it SHA-2 under BSD-3-Clause, which its crate does not say and `cargo deny` cannot see |
| Hashing | `blake3` | store, core, `fotela`, `fotela-faces`, `fotela-seal` | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception |
| Serialisation | `serde`, `serde_json` | protocol, index, media, core, `fotela`, `fotela-faces`; `serde_json` also store, sources | MIT OR Apache-2.0 |
| IDs | `ulid` | core | MIT |
| Command line | `clap` | `fotela` | MIT OR Apache-2.0 |
| EXIF and video container metadata | `nom-exif` | media | MIT |
| Type sniffing | `infer`, plus this project's own ISO BMFF brand check | media | MIT |
| Time | `chrono` (only because `nom-exif`'s types use it) | media | MIT OR Apache-2.0 |
| Time zones, with the tz database bundled (never the system's) | `jiff` | core | Unlicense OR MIT |
| `config.toml`, see §28.9 (already in the lock file through `rawler`; direct since 2026-12-04, the user's decision) | `toml` | core | MIT OR Apache-2.0 |
| Directory walking | `walkdir` | store, core, sources | Unlicense OR MIT |
| Errors | `thiserror` | protocol, store, media, index, core | MIT OR Apache-2.0 |
| Temporary folders for the decoder programs | `tempfile` | media | MIT OR Apache-2.0 |
| Image decoding and scaling (`fast_image_resize` is not used), see §16 | `image` | media, `fotela-raw` | MIT OR Apache-2.0 |
| HTTP, see §16 (`axum` with its `form` feature, for the form a browser brings from a sign-in service) | `axum`, `tokio`, `futures-util` | `fotela` | MIT; MIT; MIT OR Apache-2.0 |
| Password hashing (Argon2id), see §27; the encrypted mode's passphrase, see [Appendix A](encrypted-format.md) | `argon2` | core, `fotela-seal` | MIT OR Apache-2.0 |
| Sealing the encrypted mode's files (ChaCha20-Poly1305, and XChaCha20-Poly1305 for records and keys); the chunked layout; wiping keys from memory | `chacha20poly1305`, `aead-stream`, `zeroize` | `fotela-seal`; `zeroize` also store, index | MIT OR Apache-2.0 |
| The signature of a sign-in service's token (RS256, ES256, EdDSA), see [signing in with a sign-in service](../architecture/outside-sign-in.md) (linked in already, under `rustls`; direct since 2026-12-25) | `ring` 0.17 | `fotela` | Apache-2.0 AND ISC |
| The base64url of that token and of its keys (in the lock file already, under `argon2`; direct since 2026-12-25) | `base64ct` | `fotela` | Apache-2.0 OR MIT |
| Random numbers for salts, nonces, keys, tokens and upload ids | `getrandom` | core, `fotela`, `fotela-seal` | MIT OR Apache-2.0 |
| File-system notifications for watched folders, kept below 9, see §26 | `notify` | core | CC0-1.0 |
| The kind of file system (`statfs`), lock errors, the host name, see §29; the size of the data directory's file system (`statvfs`), see [serve](../architecture/serve.md); ending what a photo worker's session started; Unix only | `rustix` | store, `fotela`, `fotela-search`, `fotela-worker` | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT |
| The machine's memory and load, and the server's CPU time and resident memory (`system` only; `disk` too on Windows, for the data directory's disk), see [serve](../architecture/serve.md) | `sysinfo` 0.38 | `fotela` | MIT |
| DNG development, see §18 | `rawler` | `fotela-raw` only | LGPL-2.1 |
| Running the face models (pure Rust, CPU only, one thread; pinned to 0.23.12), see [faces](../architecture/faces.md); and the search model, with `tract-linalg`'s `multithread-mm` for its threads, see [search](../architecture/search.md) | `tract-onnx`, `tract-linalg` | `fotela-faces` and `fotela-search` only | MIT OR Apache-2.0 |
| The search model's tokenizer (`fancy-regex`, not Oniguruma, whose BSD-2-Clause is not on the list) | `tokenizers` | `fotela-search` | Apache-2.0 |
| TLS 1.3 for the search helper and the photo worker on another computer (ring, no TLS 1.2, the certificate pinned), and for the search model's download, see [search](../architecture/search.md) | `rustls` (`ring`) | media, `fotela`, `fotela-search`, `fotela-worker` | Apache-2.0 OR ISC OR MIT (ring: Apache-2.0 AND ISC) |
| The key and self-signed certificate of the remote search helper and of the photo worker | `rcgen` | media, `fotela`, `fotela-search`, `fotela-worker` | MIT OR Apache-2.0 |
| SHA-256: a search pack's files, the certificates' fingerprints and the households' tokens | `sha2` | media, `fotela-search`, `fotela-worker` | MIT OR Apache-2.0 |
| The pairing token compared in constant time | `subtle` | `fotela-search`, `fotela-worker` | BSD-3-Clause |
| The border file of place names, unpacked as it is downloaded, see [place names](../architecture/place-names.md) (linked in already, under `image`; direct since 2026-12-30) | `flate2` (`rust_backend`) | store | MIT OR Apache-2.0 |
| The search model's download over HTTPS, and the system's certificates it is checked against | `ureq` (`rustls-no-provider`), `rustls-native-certs` | `fotela-search` | MIT OR Apache-2.0; Apache-2.0 OR ISC OR MIT |

With the indirect dependencies, everything falls within the allow-list (MIT, Apache-2.0
including the LLVM exception, CC0-1.0, Unlicense, Zlib, Unicode-3.0), except these, which
`deny.toml` allows for the one crate each, with the reason:

- `matchit` (axum's router): BSD-3-Clause.
- `alloc-no-stdlib`, `alloc-stdlib` (reached only through `rawler`): BSD-3-Clause.
- `inotify`, `inotify-sys` (reached only through `notify`, on Linux): ISC.
- `ring` (TLS, under `rustls`, and the signatures of a sign-in service's tokens), `rustls-webpki`, `untrusted` (TLS): ISC; `subtle`: BSD-3-Clause. Approved
  by the user on 2026-12-17 for the search helper on another computer. `webpki-roots` and
  `webpki-root-certs` (CDLA-Permissive-2.0) are not on the list, so the download reads the system's
  certificates instead.
- `rawler`: LGPL-2.1. A ban rule in `deny.toml` lets only `fotela-raw` depend on it, so no LGPL
  code is linked into the `fotela` executable (plan D16).

The Mac app (`apps/mac/`, a Cargo workspace of its own) is checked against the same `deny.toml`.
Six crates that Tauri brings to it alone are allowed by name: `option-ext`, `cssparser`,
`cssparser-macros`, `selectors` and `dtoa-short` (MPL-2.0), and `brotli` (BSD-3-Clause AND MIT).
None of them is a dependency of `fotela`; where each is used, and the notice that ships with the
app, are in [the Mac app](../architecture/mac-app.md#licences). MPL-2.0 is not on the allow-list.

A second ban rule lets only `fotela-faces` and `fotela-search` depend on `tract-onnx`. Its licences need no exception,
but a model that crashes or takes too much memory must end the helper, never `serve`.

The programs that ship beside the executable are not Rust dependencies and are not checked by
`cargo deny`: the HEIC decoder (libheif and libde265, LGPL-3.0, §17), the decode-only ffmpeg
(LGPL-2.1 or later, §19) and restic (BSD-2-Clause, with one MPL-2.0 module inside, see
[restic-licences.md](restic-licences.md)). Each is a separate program, never linked into fotela.
Nor are the face models in `fotela-face-models/`: YuNet (MIT), SFace (Apache-2.0) and
EdgeFace-base (CC BY-NC-SA 4.0, personal and non-commercial use only), data files that
`fotela-faces` reads (see [faces](../architecture/faces.md)), EdgeFace never in a release and only
downloaded when an administrator chooses it; nor the search model, EmbeddingGemma 2,
as published or with its weights in 8 bits (Apache-2.0, with the Gemma Prohibited Use Policy), installed or downloaded into the models folder
and read by `fotela-search` (see [search](../architecture/search.md)).

The Docker image (`docker/Dockerfile`) adds what it is built on: `debian:trixie-slim`, whose
programs carry Debian's licences (GPL and LGPL among them), Debian's `tini` package (MIT) as
PID 1, and Debian's `ca-certificates` (MPL-2.0 for the certificates' data, GPL-2.0-or-later for
its scripts), the store the search model's download is checked against. Neither is pinned to a version, and neither is linked into fotela.

Differences from the v0.1 candidates:

- **EXIF and video use the same library, `nom-exif`**, not `kamadak-exif`. It reads EXIF directly
  from the HEIC container; this was verified with a really encoded HEIC.
- **It cannot read the `creationdate` with a time zone in a MOV** (verified on files written by
  ffmpeg: it gets only the UTC container time). This field decides the path, so a parser of about
  one hundred lines in `fotela-media` reads it itself, and it is cross-tested against the output
  of `ffprobe`.
- **RustSec marks `chrono` as unmaintained** (RUSTSEC-2026-0543, not a vulnerability). It comes
  in through `nom-exif` and cannot be replaced; `deny.toml` records an exemption with the reason.
  If `nom-exif` does not switch away from it for a long time, a replacement must be assessed.
- `windows-sys` and `tracing` are not direct dependencies (both are in the tree through other
  crates): the standard library is enough for a rename that does not overwrite, a directory flush
  and a file lock, and fotela prints directly instead of logging through `tracing`.

**Later phases**

| Phase | Purpose | Candidate | Licence | State |
|---|---|---|---|---|
| P4 | Inference | Rust bindings of ONNX Runtime | MIT | Not used: `tract` (above) runs the face models and matched onnxruntime on every output, 2026-12-04 |
| P5 | Database encryption | SQLite3 Multiple Ciphers | MIT | In use since 2026-12-24 (above), with no key given yet. SQLCipher was as fast in a trial but needs OpenSSL [A4] |

This document cites no function signature of any third-party library; when one is used, that
library's documentation at the time is what counts.

Toolchain: Rust stable (1.100 during development), the 2024 edition, at least 1.91: the
standard library's file locks need 1.89, and the face helper `fotela-faces` 1.91, because `tract`
0.23 does (0.22.1 builds on 1.89 but ran the recognition models 3.3 times slower, and gave wrong
EdgeFace vectors with a symbolic batch). The CI configuration is in `.github/workflows/ci.yml`: a
matrix of three platforms (Linux x86_64, macOS, Windows) runs the format check, clippy and all
tests, and another job runs `cargo deny check`. It runs on every pull request and on every push to
`main`; `scripts/ci-changes.sh` decides from the files touched what runs, and a weekly run and runs
by hand test everything (see [CI and releases](../guides/ci-and-releases.md)). The tests use
`--no-fail-fast`, so when one test program fails the others still run to the end.

---
