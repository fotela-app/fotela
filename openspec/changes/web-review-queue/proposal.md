# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Nothing here is approved for implementation: `/team-build web-review-queue` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P2 lists "rules, review queue"; plan 3.7 describes the queue for faces (J/K to move, digits to assign, X to exclude, 60 a minute). There is already material to review before any ML exists: assets tagged `time zone unknown` and `date near upload` by `fotela takeout`, and undated assets. "Rules" is not defined anywhere in the plan and is an open question here, not a design.

## What Changes

- A review page: one asset at a time from a queue, keyboard driven, each decision one journal operation, with skip and back.
- Queues that exist today: no capture time; `time zone unknown`; `date near upload`. Each defines its question and the operations its answers record.
- A queue is a query plus a small set of actions, so P4's face clusters become one more queue.
- Rules: only after the user says what they are (see open questions).

Out of scope:

- Faces (`face-clustering`).
- Anything that decides without a person.

design.md section 11 (the frozen on-disk format): not touched for the queue. Rules, if they are stored conditions that tag or file assets automatically, would be new durable data and possibly a new operation: a format decision.

Needs the user's decision before it is built (standing rules it comes near):

- What "rules" means: saved searches, auto-album conditions, import-time tagging? Nothing is designed until this is answered.

## Capabilities

### New Capabilities

- `review-queue`: going through assets that need a person's decision, one at a time, quickly.

## Impact

- `crates/fotela/src/web/`, `serve.rs`: queue queries, the page.
- `fotela-index/src/query.rs`.
