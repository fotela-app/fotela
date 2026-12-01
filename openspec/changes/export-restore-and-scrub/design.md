# Design

## Context

`verify --full` rehashes everything in one run and records nothing (design 0.1 item 13: `status` shows no last-verify result because `verify` is read-only). `reextract` already skips sidecars from a newer extractor. Restore exists after `backup-local-directory`.

## Goals / Non-Goals

**Goals:**

- P6's criteria.
- The user can retire Immich on evidence.

**Non-Goals:**

- New backup backends.
- Alert delivery beyond a hook (email or webhook).
- High availability.

## Decisions

**1. Scrub is `verify` in slices**, the same checks, not a second checker.

**2. Export reads through the store**, so it works for both modes.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Where findings and "last scrub" live.
- Export layout: fotela's own date tree, or albums as folders with links?
- Reference hardware for the 30-minute criterion.
