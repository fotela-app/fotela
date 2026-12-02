# Proposal

> Written 2026-11-30 as part of acting on the Immich survey (`docs/plans/2026-11-30-immich-feature-and-release-survey.md`) and plan D21/D22. Nothing here is approved for implementation: `/team-build share-albums` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan 3.0, deal breaker B1: the first thing people give up on Immich for is that a family cannot use one library together. The evidence is issue #12614 (1020 reactions, 260 comments, open since 2024), and two r/immich threads that say it in words ("I still need to use Google Photos for anything involving friends or family", "until you try using it with family"). Immich cannot fix this now because a face and an album belong to an account there; fotela is not written that way yet, so it can (plan D22, 2026-11-30).

Split out of `share-links` on 2026-11-30 (plan D21, survey D10): links for people **outside** the library keep their own listener and threat model and stay in `share-links`. This change is the **household half** — the people who already have accounts on the instance.

The other half of B1 is faces (plan P4, `face-clustering`), which needs the same "belongs to the library" decision. Do not start this change without D22 written into `docs/plan.md` and the docs (`docs/architecture/`) and the main specs, or P4 will have to migrate.

## What Changes

- **Read albums at all: done by `web-organise` (2026-12-02).** The reads exist: `GET /api/v1/libraries/{slug}/albums` (title, count, a cover that is the album's first photo), `GET …/assets?album=<id>` (one album in pages: the dated by wall-clock capture time, then the undated, not the `(sort_ts, asset_id)` cursor once planned here) and `…/assets/ids?album=<id>`; and the page lists albums, opens one, makes, renames and deletes them, and adds and removes photos (`docs/architecture/app-interface.md` §31.5, `web-page.md` §32.8). Left for this change: **setting the cover** (there is no operation for it yet: a format addition, the user's decision).
- **Albums belong to the library, not to the account that made them** (D22). Any account that can write the library can change every album in it. There is no per-album owner and no private album; a private album would be a library.
- **Deleting another person's asset goes to the shared trash**, and the journal records who did it. A person can always see what they uploaded (the existing `sources` line does that); they cannot always delete it without an admin.
- **More than one writer per library.** Today a library has one owner (`accounts-and-auth`, design §27); the grant levels are owner, write, read. Add: any number of accounts may hold `write` and may hand it on to another account if the owner allows delegation. The owner stays one account and is the only one who may delete the library.

D23 (2026-12-02, `docs/plans/2026-12-02-sharing-must-haves.md`) makes this change the home of two must-haves: **S1**, the album owns the photo (an album belongs to the library, every writer may change it, deleting another person's upload goes to the shared trash and the journal names who), and **S4**, access is a level per person rather than a switch per album (each account holds its own grant, adding is always explicit, removal takes effect at once, and a level is not handed on unless the owner allows). Both must hold before daily use by the family (plan D21 tier two), not only before public promotion. The requirements are in `specs/albums/spec.md`.

- **The page**: the albums list, the album screen and "add to album" in a selection exist (`web-organise`); left here: the album's own cover choice, and showing who changed an album. Only what works appears; nothing is a disabled button (design §32).

Out of scope:

- Links for people without an account (`share-links`).
- Faces and people (`face-clustering`, plan P4).
- Nested albums, smart albums, collaborative editing of an album's order.
- Any change to the on-disk format: albums are already journal operations, so nothing new is written to `meta/`.

design §11 (`docs/reference/what-must-never-change.md`, the frozen on-disk format): comes near it. "Album belongs to the library" is a rule about who may send which existing operation, not a new field, so it should be settleable without a format change. If a per-album owner turns out to be wanted after all, that **is** a format addition (a new field in the album operation) and the user decides.

Needs the user's decision before it is built:

- Whether a `write` grant may be delegated by that account, or only by the owner.
- Whether a person may delete anything they can see, or only their own uploads (recommended: anything they can see, because the alternative is that a shared library cannot be cleaned up, which is exactly the complaint in the Synology comparison threads).
- Whether "hide an album from some accounts" is in scope (recommended: no; a library is the unit of privacy, as §27 says).

## Capabilities

### New Capabilities

- `albums`: reading an album back, changing it, and who may do so when a library has several writers.

### Modified Capabilities

- `accounts`: a grant level may be held by several accounts; `write` may be delegated (if the user approves it).
- `write-api`: the album operations gain their read side and their routes.

## Impact

- `fotela-index/src/query.rs`, `apply.rs`: album reads and the album timeline.
- `fotela-core/src/view.rs`: list, one album, cover.
- `crates/fotela/src/serve.rs`: the routes, each an entry in `table()` and in `what_each_route_needs_is_exactly_this`.
- `crates/fotela/src/auth.rs`: `decide` learns nothing new about albums; the grant check stays per library.
- `web/src/`: the albums screens.
- Tests: two accounts on one library, each deleting the other's uploads; the real-binary harness in `crates/fotela/tests/common/mod.rs`; a headless walk.
- `SCHEMA_VERSION` unchanged; no sidecar or journal field changes.
