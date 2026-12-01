# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build semantic-search` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P4: a CLIP index and search by description ("beach at sunset"). Plan 3.9: ML runs locally by default, an API is optional, and every result can be thrown away and recomputed. Results go only to `derived/` and the ML layer of `asset_field` (design 10); User always outranks Ml, Ml never overrides User or Exif.

## What Changes

- An embedding per image, computed locally from the 1440 thumbnail by a model that ships with fotela or is installed explicitly from a file (never downloaded silently), stored under `derived/` keyed by content hash and model version.
- `fotela ml index --library <slug>` (resumable, bounded memory and CPU) and `fotela ml clear`.
- `/api/search?q=` and a search box: text is embedded by the same model and assets are ranked by similarity.
- Inference runs in a separate helper program, as the decoders do, if the runtime's licence or size argues for it.

Out of scope:

- Faces (`face-clustering`).
- Generated captions (the plan says to defer them).
- Remote API models.
- Search over metadata text (a separate, simple feature).

design.md section 11 (the frozen on-disk format): not touched. Embeddings are a cache; nothing ML writes reaches sidecars or journals.

Needs the user's decision before it is built (standing rules it comes near):

- ONNX Runtime (or another runtime) as a dependency or a shipped helper: size, licence, three platforms (plan risk 15 mentions an ONNX Runtime incident to verify).
- Which model, its licence, and that its weights ship in the package ("users install nothing", no download at first run).
- Package size: a CLIP model is hundreds of megabytes.

## Capabilities

### New Capabilities

- `search`: finding pictures by describing them.

## Impact

- A new crate or helper for inference; `fotela-core`: indexing, search.
- `serve.rs`, `web/`: search.
- `Cargo.toml`, `deny.toml`, packaging scripts.
