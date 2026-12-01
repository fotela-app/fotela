# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Revised 2026-11-27 after the design review: the user settled the open questions (see design.md, decisions 1 and 7) and the premise was checked against the code. Briefs are in `briefs/`.

## Why

A Live Photo's two halves imported separately stay two assets. Design 5.3 defined the remedy in P0: the importer adds the absorbed asset's blobs to the kept asset's sidecar and rewrites the absorbed sidecar into a stub `{ "v": 1, "asset_id", "merged_into" }`; rebuild already turns a stub into an alias and resolves journal references through it (tested). The action itself was left for P1, together with pairing by Apple's content identifier (design 13.1).

## What Changes

- `fotela merge <kept> <absorbed> --library <slug> [--apply]`: the importer-side action of design 5.3, for a picture and its video. No file moves, no journal record; the index is rebuilt afterwards.
- The sidecar's `exif` section gains an optional `content_identifier` (Apple's identifier tying a Live Photo's picture to its video), written by extractor 3; `fotela reextract` fills it into existing sidecars.
- Pairing after the fact: `fotela repair --pair-live-photos [--apply]` finds image and video assets with the same content identifier and merges them.
- `GET /o/<asset_id>?role=live_video` serves a non-primary blob, and the page plays the video half of a Live Photo (design 19.4 lists it as not done). `/o/` and `/t/` follow merge aliases.

Out of scope:

- Merging from the web page.
- Bursts and RAW+JPEG groups (plan 3.16; a different relation).
- Android Motion Photo (one file with a video inside).
- Un-merging.

design.md section 11 (the frozen on-disk format): exercised and added to, not changed. The stub form and `merged_into` are part of sidecar v1 as written in design 5.3, and this is the first code that writes them. `exif.content_identifier` is a new optional key: additive, `v` stays 1, the existing golden bytes are untouched and a new golden test pins it. This is the second place, after `reextract`, that rewrites an existing sidecar; the rule "only the importer writes sidecars" covers it because design 5.3 calls merging an importer action. `meta/<slug>/.merging` is a transient marker like `.importing`.

Decided by the user on 2026-11-27:

- A merge is an importer action only, with no journal record, and rewriting the two sidecars is within design 5.3.
- The content identifier goes in the sidecar (`exif.content_identifier`, `EXTRACTOR_VERSION` 3, a `reextract` rule that lets version 3 change only that field).

## Capabilities

### New Capabilities

- `merge`: making one asset out of two that are halves of the same thing.

### Modified Capabilities

- `originals`: "The original is served exactly as stored" is widened to a named blob; two new requirements cover a role the asset does not have and the id of a merged asset.
- `viewer-page`: a new requirement for playing the video half.

## Impact

- `fotela-protocol`: `Exif::content_identifier`, a golden test; `EXTRACTOR_VERSION` 3.
- `fotela-media`: content identifier extraction (Apple MakerNote, QuickTime `mdta` key); testkit builders.
- `fotela-index`: `asset.content_identifier`, `SCHEMA_VERSION` 2, the pairing candidates query; the blob lookup takes a role and follows aliases; the timeline row says whether there is a video half. `put_sidecar`'s stub arm is unchanged: a merge rebuilds the index (design.md, decision 5).
- `fotela-core`: the merge action with its `.merging` marker, recovery, failpoints, `verify` warning; `reextract` rule for version 3; the pairing repair; `Viewer` serves a blob by role.
- `crates/fotela`: `merge`, `repair --pair-live-photos`; `?role=` on `/o/`; `web/` plays the video half.
