# Design

## Context

`fotela-store` has `BlobStore`, `MetaStore`, `DerivedStore`, a plain implementation and a `conformance` module written for reuse. Locators are opaque above the store. HEIC and video decoding write a plaintext temp copy today (the decoders need a file).

## Goals / Non-Goals

**Goals:**

- P5's store criteria.
- The upper layers do not change: encryption is a store.

**Non-Goals:**

- SQLCipher, unlocking, the passphrase flow, plaintext hygiene (`encrypted-instance`).
- `fotela push` (`push-to-server`).
- Converting an existing instance between modes (D1: not possible in place).
- End-to-end encryption (D2: not done).

## Decisions

**1. Appendix A as written**, corrected only where the chosen STREAM implementation differs.

**2. No hand-rolled primitives.**

**3. Vectors before features**: the format is pinned by vectors before the store is built on it.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Who reviews the cryptography.
- Whether `derived/` content in encrypted mode is keyed per library (thumbnails are shared by content hash across libraries today).

## Risks / Trade-offs

- Used by few, breaks quietly (plan risk 16): only the shared conformance suite and CI on both keep it honest.
