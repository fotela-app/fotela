# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Gated on 2026-11-30: plan D21 makes this the gate for public rollout (survey §6, cause B2, discussion #2451 with 703 votes: the server administrator can read every photo). Nothing here is approved for implementation: `/team-build encrypted-instance` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

With an encrypted store, an instance still needs everything around it (plan 3.8, P5): choosing the mode at `init`, a database that is encrypted as a whole (D13, SQLCipher), unlocking at every start with a passphrase that is never on disk (D8), a recovery code, and no plaintext leaking through temp files, logs, core dumps or swap. Criteria: before unlocking no data route works; ciphertext plus passphrase restores on a new machine; ciphertext plus recovery code resets the passphrase.

## What Changes

- `fotela init --encrypted`: generates the master key, a multi-word passphrase by default (a chosen one must pass a strength check), a recovery code the user must confirm having written down.
- The index under SQLCipher with a key derived from the system key, behind a cargo feature `encrypted-mode` (plan 3.8).
- `serve` starts locked: only an unlock page is served; `fotela unlock` reads the passphrase from standard input. Every other command asks for it or reads it from standard input.
- `fotela passphrase change`, `fotela passphrase reset --recovery-code`.
- Plaintext hygiene: decoders get their input without a plaintext file on the provider's disk (pipe, or a memory-backed temp directory), core dumps disabled, a swap warning, key pages locked, no paths or names in logs.
- An optional "needs unlocking" notification hook.

Out of scope:

- Auto-unlock from a key on disk (D8: removed).
- Watch folders in encrypted mode (off by default).
- External libraries in encrypted mode (D14).
- Switching modes in place.

design.md section 11 (the frozen on-disk format): not touched for plaintext mode.

Needs the user's decision before it is built (standing rules it comes near):

- SQLCipher brings OpenSSL (or the system's crypto on macOS): breaks the "rustls, no OpenSSL" policy, as plan 3.8 and risk 13 say. Its licence and build on three platforms need your decision.
- Whether release packages for macOS and Windows include the encrypted mode.

## Capabilities

### New Capabilities

- `encrypted-instance`: running fotela on a host that must not be able to read the library.

## Impact

- `fotela-index`: SQLCipher behind a feature.
- `fotela-core`: instance mode, unlock state, keyring use.
- `fotela-media`: decoder input without a disk file (`heif.rs`, `video.rs`).
- `serve.rs`, `web/`: unlock page.
- `Cargo.toml`, `deny.toml`, CI matrix (the feature on and off).
