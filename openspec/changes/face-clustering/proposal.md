# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Bound to plan D22 on 2026-11-30: a name belongs to the **library**, not to the account that confirmed it, because Immich's per-account faces are the first reason families give up on it (survey §6, issue #12614). Two accounts that can write one library see the same people and may confirm each other's clusters. Nothing here is approved for implementation: `/team-build face-clustering` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P4 and 3.7: faces are detected and grouped, never assigned automatically; a person confirms through the review queue; must-link and cannot-link constraints are hard. Criterion: on 1,000 labelled pictures, pairs placed in the same candidate cluster are the same person at least 95% of the time; zero constraint violations; everything ML can be undone and recomputed. Risk 3 settled the models: YuNet (MIT) for detection and SFace (Apache-2.0) for recognition, since insightface weights need a commercial licence.

## What Changes

- Detection and embedding of faces from thumbnails, stored under `derived/` (boxes, vectors), keyed by content hash and model version.
- Conservative clustering into candidate groups that respects every must-link and cannot-link a person has given.
- A face queue in the review page: confirm a cluster as a person, split, exclude a face, name a person. A person's decisions are journal operations and survive recomputation.
- `fotela ml faces --library <slug>`, `fotela ml clear --faces`.
- Names imported from Immich are matched to detected faces by box overlap and become must-links (plan 3.13).

Out of scope:

- Assigning a name without a person confirming.
- Recognition of people in video.
- Any model whose licence forbids shipping it.

design.md section 11 (the frozen on-disk format): comes near it. The journal has no people operation today: design 5.3 lists naming a person and must-link / cannot-link as P4 additions, and the protocol's own test uses `person.name` as its example of an unknown operation. Naming a person, must-link, cannot-link, "this face is this person" and "not a face" are decisions a person makes, so they belong in the journal as new operations: a format addition for the user to approve. Faces are identified to the journal by something stable across recomputation (content hash plus box), which must be designed.

Needs the user's decision before it is built (standing rules it comes near):

- New journal operations for face decisions.
- The models and their weights shipping in the package; the runtime (shared with `semantic-search`).
- A labelled sample of 1,000 real pictures for the criterion: private data, made by the user.

## Capabilities

### New Capabilities

- `faces`: finding the same person across pictures, with a person always making the call.

## Impact

- Inference helper (shared with search); `fotela-core`: detection, clustering, constraints.
- `fotela-protocol`: operations (if approved).
- `fotela-index`: `apply_record` for them; `equivalence`.
- `web/`: the face queue.
