# Design

## Context

`heif.rs` and `video.rs` copy the original to a temp folder because the decoder needs a seekable file; `raw.rs` already uses a pipe. The index is `rusqlite` bundled. `Instance::open` decides the store implementation.

## Goals / Non-Goals

**Goals:**

- P5's instance criteria.
- Plaintext mode builds and behaves exactly as before with the feature off.

**Non-Goals:**

- Auto-unlock from a key on disk (D8: removed).
- Watch folders in encrypted mode (off by default).
- External libraries in encrypted mode (D14).
- Switching modes in place.

## Decisions

**1. Mode is recorded in the instance document and never changes.**

**2. Locked is a state of the server, not an error**: one router that serves only the unlock page.

**3. Temp plaintext goes to memory-backed storage or a pipe**, per platform, verified by a test that watches the temp directory.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- SQLCipher's linking per platform (the user's decision above).
- ffmpeg needs to seek: memory-backed temp directory on each system, or is there a pipe-only path for the frame rule?
- Session and account data while locked: can anyone log in before unlock? (No data to check a password against.)
