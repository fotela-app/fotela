# Proposal

> Written 2026-11-26 as part of laying the remaining plan out as changes. Split on 2026-11-30 (plan D21, survey D10): albums shared with people who already have accounts moved to `share-albums`; this change is only the links for people outside the library. Nothing here is approved for implementation: `/team-build share-links` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan P3 and 3.6: share an album with someone who has no account, by a capability link that can carry a password and an expiry, can be revoked, and leaves an audit trail. The share routes listen on their own port so that only that port needs exposing. Criteria: a browser that is not logged in sees the album; a revoked link answers 403; the audit answers who saw what and when; with only the share port exposed, the management API is unreachable from outside.

## What Changes

- Create, list and revoke share links for an album, one photo or a chosen set of photos (CLI and page); optional password; an end time 30 days out by default, which the person making the link can change or set to "never", then and later while the link is live (decided 2026-12-02); one list of every live link with its last use (plan D23 S5, decided 2026-12-02). Only a hash of the token is stored.
- A second listener, `serve --share-listen <addr>`, serving only the read-only share page, its thumbnails and (if the link allows) originals.
- Share responses forbid shared caches (`private, no-store` or equivalent), so a revoked link cannot keep being read from a cache.
- An audit record per view: which link, when, from where, what.
- Rate limits separate from the management side.

D23 (2026-12-02, `docs/plans/2026-12-02-sharing-must-haves.md`, not published) makes this change the home of three must-haves: **S5**, a link shows and does not accept (reading only, never adding, never a place in a stranger's account, revocation 403 at once); **S2**, what a link serves for download is the original byte for byte, and any limit is stated and not silent, with a labelled JPEG copy offered beside it; and the link half of **S3**, a link's album can be taken whole, with what every contributor added. All three must hold before public promotion (plan D21 tier three). The requirements are in `specs/sharing/spec.md`.

Out of scope:

- Sharing to accounts (library grants and the album grant of `share-albums` cover that).
- Uploads through a share link.
- Comments or reactions (plan P10, a later phase).

design.md section 11 (the frozen on-disk format): comes near it. Shares are something a person decides, so they belong in the truth files. Plan P0 lists "share" among the protocol's formats, but none of the journal's thirteen operations is a share operation and no share document exists in `fotela-protocol`. Design 10 and 13.2 already say where shares go: whole-file snapshots under `meta/system/` through `MetaStore::put_doc`, holding only the token's hash, restored from there and not from a journal. That document is a format addition for the user to approve; where the audit trail goes is not said anywhere.

Needs the user's decision before it is built (standing rules it comes near):

- A second listening port facing the internet.
- Where shares and the audit trail are stored (a new op or document).
- Whether originals may be downloaded through a link by default.

## Capabilities

### New Capabilities

- `sharing`: letting someone without an account see an album through a link that can be limited and taken back.

## Impact

- `fotela-protocol`: share format (if new).
- `fotela-core`: shares, audit.
- `serve.rs`: second listener and router; `web/`: share page.
- Security review.
