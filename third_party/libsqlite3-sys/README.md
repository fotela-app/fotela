# libsqlite3-sys, with SQLite3 Multiple Ciphers underneath

`rusqlite` reaches SQLite through the crate `libsqlite3-sys`, which compiles SQLite itself. This crate takes its place in fotela's build (`[patch.crates-io]` in the workspace's `Cargo.toml`) and compiles [SQLite3 Multiple Ciphers](https://github.com/utelle/SQLite3MultipleCiphers) instead: the same SQLite, with a layer that can encrypt a database file. A database opened without a key is an ordinary SQLite file, as before.

| File | From |
| --- | --- |
| `src/bindings.rs`, `src/error.rs`, `src/lib.rs`, `LICENSE` | `libsqlite3-sys` 0.40.0, the bindings under another name, the parts for other builds taken out of `lib.rs` |
| `build.rs` | Ours. SQLite gets the switches `libsqlite3-sys` 0.40.0 gives it, and three things differ: temporary files are never written, unused ciphers are left out, nothing on the computer is looked for |
| `LICENSE-SQLite3MultipleCiphers` | That library's licence, for the licence file of a release |
| The C source | Not here: the crate `sqlite3mc-src`, which holds the release's files unchanged (compared byte for byte with the official 2.8.0 on 2026-12-24) |

## When rusqlite is updated

A new `rusqlite` may ask for another `libsqlite3-sys`. Cargo then warns that the patch is not used and builds plain SQLite again, and `crates/fotela-index/src/cipher_tests.rs` fails. Move these together:

1. `version` in this `Cargo.toml` to what `rusqlite` asks for, and `src/` to that version's files.
2. `sqlite3mc-src` to a release with the same SQLite version. If there is none yet, `rusqlite` waits.
3. The switches in `build.rs`, compared with the new version's `build.rs`.
4. The C source compared again with the official release's zip file.
