# Design

## Context

`asset_field.source` has an Ml layer below User. The journal has no people operation yet (design 5.3 lists them as P4 additions). `web-review-queue` provides the page.

## Goals / Non-Goals

**Goals:**

- Plan P4's criteria.
- Twins and lookalikes are handled by constraints, not by a threshold.

**Non-Goals:**

- Assigning a name without a person confirming.
- Recognition of people in video.
- Any model whose licence forbids shipping it.

## Decisions

**1. Constraints first, similarity second**: clustering is constrained from the start, not post-filtered.

**2. Faces are derived; decisions are truth.**

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Operation set and how a face is identified in it.
- Where the labelled sample comes from, and how precision is measured without pictures entering a conversation.
- Compare YuNet + SFace on real samples before building (the plan requires it).
