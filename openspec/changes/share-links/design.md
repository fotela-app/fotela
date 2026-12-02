# Design

## Context

After `accounts-and-auth` every route is behind a session guard. Albums exist. Thumbnails are cached forever by versioned URL (`immutable`), which is exactly what a revocable share must not do.

## Goals / Non-Goals

**Goals:**

- Plan P3's four criteria.
- Revocation is immediate, including caches.

**Non-Goals:**

- Sharing to accounts (grants cover that).
- Uploads through a share link.
- Comments or reactions (plan P10, a later phase).

## Decisions

**1. A separate router on a separate listener**, built from an allow-list of routes, so a new management route cannot leak onto it.

**2. Share thumbnails use share-scoped URLs and no shared caching**, distinct from the logged-in thumbnail URLs.

## Open Questions

These are the user's to settle before briefs are written; none is decided here.

- Storage of the audit trail (shares themselves are `meta/system/` snapshots by design 10), and the share document's format.
- Does the audit log grow without bound; retention?
- Should a link pin the album's content at creation or follow the album?
