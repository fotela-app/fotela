# Design

## Context

The page is three static files with a strict CSP. Thumbnails are cached `immutable` by versioned URL; originals are `private, no-cache`. iPhone uploads arrive as HEIC, decoded by the server's bundled decoder.

## Goals / Non-Goals

**Goals:**

- Plan P8's criterion on a real iPhone.
- Honest about what a web page cannot do.

**Non-Goals:**

- Background backup (a platform limit, not a bug).
- A native app (D4).
- Offline editing with later sync.

## Decisions

**1. One upload API** for `fotela push` and the page.

**2. The queue stores file handles and progress, not file contents**, where the browser allows; otherwise it re-reads the chosen file.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- How much of P8 is wanted once the watch folder exists.
- Hashing 300 large files in a phone browser: time and memory.
- Who tests on an iPhone (nobody has tried Safari at all yet).
