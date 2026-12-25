# fotela-seal

The encrypted mode's format in code, and all of fotela's cryptography for it, so that one small crate is what a reviewer reads. The format itself is [encrypted-format](../../docs/reference/encrypted-format.md); this says only where each part of it is.

**The format is version 0: not reviewed. `fotela-store` keeps an encrypted data directory in it, and no command makes one yet.**

| File | Holds |
| --- | --- |
| `src/keys.rs` | The three kinds of key, what is derived from them, the names of files (A.1) |
| `src/header.rs` | The 64 bytes every sealed file begins with (A.2) |
| `src/container.rs` | Files written once: a writer, and a reader that can jump (A.3) |
| `src/records.rs` | Files that grow, and what a torn end is (A.4) |
| `src/keyring.rs` | The keyring, passphrases and the recovery code (A.5) |
| `src/vectors.rs` | The test that makes `vectors/vectors.json` again (A.6) |
| `vectors/open.py` | The second implementation, in Python; it also opens a whole data directory without fotela |

- The crate opens no file and knows no path: it is given readers, writers and names.
- Every salt and nonce comes from the operating system's random numbers. Fixed ones are possible only from inside the crate, for the vectors.
- An error never says which key was wrong or what was in a file.

```sh
cargo test -p fotela-seal
FOTELA_WRITE_VECTORS=1 cargo test -p fotela-seal vectors    # after a deliberate change of the format, before version 1
uv run crates/fotela-seal/vectors/open.py                   # or python3 with the package `cryptography`
uv run crates/fotela-seal/vectors/open.py <data directory> <new folder>    # everything in it, in the clear; the passphrase on the standard input
```
