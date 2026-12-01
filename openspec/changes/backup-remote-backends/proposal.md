# Proposal

> Changed 2026-12-01: backups are made by restic (change `backup-local-directory`, design 34), which has S3 and sftp, encryption and incremental snapshots of its own. What is left here is the address and credentials of a remote, a password that is required, and restoring the metadata first. The text below predates that.

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build backup-remote-backends` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

D11 and plan 3.14: one command, three backends. The local one comes first (`backup-local-directory`); this adds S3-compatible storage and rsync-over-ssh, and the rule that anything pushed to a remote is encrypted by default whatever the instance's mode, under a separate backup passphrase, with object names that are keyed hashes. Plan P6's criterion: the "passphrase kept apart from the backup" procedure is walked through for real once.

## What Changes

- Backends behind the trait of `backup-local-directory`: `--to s3://...` (any S3-compatible endpoint) and `--to ssh://host/path`.
- A plaintext instance pushing to a remote encrypts with the `encrypted-store` container under a key from a backup passphrase set at first push, with its own recovery code and a forced confirmation step. An encrypted instance pushes its ciphertext as it is.
- Remote object names are keyed hashes derived from the backup key; the name-to-path table is in the encrypted manifest. The manifest records ciphertext hashes, so `backup verify` needs no key.
- Restore from a remote, metadata first: the timeline works while originals are still coming back (plan 3.14).
- Delayed deletion on the remote, as for the local backend.

Out of scope:

- Scheduling (`export-restore-and-scrub`).
- Versioned snapshots or point-in-time restore.
- Cloud provider SDKs beyond what S3-compatible needs.

design.md section 11 (the frozen on-disk format): not touched. The backup's manifest and object layout are their own format, frozen once shipped.

Needs the user's decision before it is built (standing rules it comes near):

- Which backend is the main one (decision card).
- S3 client, ssh transport: dependencies and licences; and these are outbound connections, made only when asked.
- Credentials for the remote: where they are kept.

## Capabilities

### Modified Capabilities

- `backup`: remote backends, and encryption of whatever leaves the machine.

## Impact

- `fotela-core/src/backup/`: two backends, encryption on push, staged restore.
- `Cargo.toml`, `deny.toml`.
- A fake S3 and an ssh target for tests.
