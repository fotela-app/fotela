# Design

## Context

`takeout` tags assets `time zone unknown` and `date near upload`; 42 of the acceptance sample's dates are scan times, which the user wanted marked so they can be cleared together. The undated timeline is a separate cursor.

## Goals / Non-Goals

**Goals:**

- The existing flags can be worked off in minutes.
- The queue is ready for face clusters without redesign.

**Non-Goals:**

- Faces (`face-clustering`).
- Anything that decides without a person.

## Decisions

**1. A queue is defined in code, not stored**, until rules are decided.

**2. Undo is the inverse operation**, never a deleted record.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- What rules are.
- Which actions the date queues offer: set a date by hand, clear the Takeout date, confirm it.
