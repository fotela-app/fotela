# Design

## Context

Thumbnails at 1440 exist for everything decodable, made on demand; decoders run as separate programs gated by a self-check on a known picture. `DerivedStore` is the cache interface.

## Goals / Non-Goals

**Goals:**

- Useful search on a family library, fully local.
- Deleting `derived/` loses only time.

**Non-Goals:**

- Faces (`face-clustering`).
- Generated captions (the plan says to defer them).
- Remote API models.
- Search over metadata text (a separate, simple feature).

## Decisions

**1. Embeddings are derived data**, keyed by content hash and model version.

**2. The model is checked like a decoder**: it must embed a known picture and a known text to the expected neighbourhood before it is used.

**3. Brute-force similarity first**: 100,000 vectors fit in memory; an index structure only if measured need.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Runtime and model (the user's decision above).
- In-process or helper program.
- Videos: one frame, several, or none.
