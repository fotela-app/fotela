# Proposal

> Written 2026-11-30 as part of acting on the Immich survey (`docs/plans/2026-11-30-immich-feature-and-release-survey.md`, not published) and plan D21/D22. Nothing here is approved for implementation: `/team-build share-albums` starts at its phase 2 (check the premise against the code, settle the open questions with the user), and briefs are written only after that.

## Why

Plan 3.0, deal breaker B1: the first thing people give up on Immich for is that a family cannot use one library together. The evidence is issue #12614 (1020 reactions, 260 comments, open since 2024), and two r/immich threads that say it in words ("I still need to use Google Photos for anything involving friends or family", "until you try using it with family"). Immich cannot fix this now because a face and an album belong to an account there; fotela is not written that way yet, so it can (plan D22, 2026-11-30).

Split out of `share-links` on 2026-11-30 (plan D21, survey D10): links for people **outside** the library keep their own listener and threat model and stay in `share-links`. This change is the **household half** — the people who already have accounts on the instance.

The other half of B1 is faces (plan P4, `face-clustering`), which needs the same "belongs to the library" decision. Do not start this change without D22 written into `docs/plan.md` and the docs (`docs/architecture/`) and the main specs, or P4 will have to migrate.

## What Changes

- **Read albums at all: done by `web-organise` (2026-12-02).** The reads exist: `GET /api/v1/libraries/{slug}/albums` (title, count, a cover that is the album's first photo), `GET …/assets?album=<id>` (one album in pages: the dated by wall-clock capture time, then the undated, not the `(sort_ts, asset_id)` cursor once planned here) and `…/assets/ids?album=<id>`; and the page lists albums, opens one, makes, renames and deletes them, and adds and removes photos (`docs/architecture/app-interface.md` §31.5, `web-page.md` §32.8). Left for this change: **setting the cover** (there is no operation for it yet: a format addition, the user's decision).
- **Albums belong to the library, not to the account that made them** (D22). Any account that can write the library can change every album in it. Inside a library there is no per-album owner and no album hidden from a member.
- **Deleting another person's asset goes to the shared trash**, and the journal records who did it. A person can always see what they uploaded (the existing `sources` line does that); they cannot always delete it without an admin.
- **More than one writer per library.** Today a library has one owner (`accounts-and-auth`, design §27); the grant levels are owner, write, read. Add: any number of accounts may hold `write` and may hand it on to another account if the owner allows delegation. The owner stays one account and is the only one who may delete the library.
- **An album can be shown to an account outside the library** (decided 2026-12-02, plan D23 S4). The album has a switch, shared or not, and each account it is shown to is named one by one with a level (`read`, which includes saving originals). The album and its assets stay in the library; the other account sees the album under "Shared with me", and every other request it makes about that library answers 404, as for a library that does not exist. Switching the album's sharing off keeps the list of accounts and refuses all of them; removing one account refuses that one. Both take effect on the next request. An album grant never becomes a library grant, and it cannot be handed on.
- **Taking an album whole** (plan D23 S3, decided 2026-12-02): any account that may read an album saves all of it in one action from the page, with every contributor's originals. The answer is streamed; nothing is written under the data directory for it (`serve` writes eight things only).
- **Saving** (plan D23 S2): what an account saves is the original byte for byte; a JPEG copy may be offered beside it, labelled as a copy and never the default.

D23 (2026-12-02, `docs/plans/2026-12-02-sharing-must-haves.md`, not published) makes this change the home of two must-haves: **S1**, the album owns the photo (an album belongs to the library, every writer may change it, deleting another person's upload goes to the shared trash and the journal names who), and **S4**, access is a level per person, on the library or on one album (each account holds its own grant, adding is always explicit, removal takes effect on the next request, a level is not handed on unless the owner allows, and one album can be shown to an account outside the library). Both must hold before daily use by the family (plan D21 tier two), not only before public promotion. The requirements are in `specs/albums/spec.md`.

- **The page**: the albums list, the album screen and "add to album" in a selection exist (`web-organise`); left here: the album's own cover choice, and showing who changed an album. Only what works appears; nothing is a disabled button (design §32).

Out of scope:

- Links for people without an account (`share-links`).
- Faces and people (`face-clustering`, plan P4).
- Nested albums, smart albums, collaborative editing of an album's order.
- Any change to the sidecar or to an existing journal operation. The three sharing operations are the one format addition here (see below).

design §11 (`docs/reference/what-must-never-change.md`, the frozen on-disk format): comes near it. "Album belongs to the library" is a rule about who may send which existing operation, not a new field, so it should be settleable without a format change. If a per-album owner turns out to be wanted after all, that **is** a format addition (a new field in the album operation) and the user decides. **The album grant is a format addition**: approved at phase 2 (2026-12-02) as three new journal operations with golden tests in `fotela-protocol/src/journal.rs`; `meta/system/accounts.json` does not change.

Decided with the user on 2026-12-02 (phase 2; reasons in `design.md`):

- Album sharing is three new journal operations (`album.share`, `album.grant` with a level, only `reader` for now, `album.revoke`), not fields in the account document. A format addition; `SCHEMA_VERSION` 9.
- Library grants stay with administrators; no delegation.
- A writer may delete anything it can see (already true).
- No album is hidden from a member.
- Any writer of the library may share an album; an account it is shown to only reads.
- The cover stays the album's first asset; no cover operation.
- Writers choose people from a list of names (`GET /api/v1/people`).
- Taking an album whole is a streamed ZIP of stored entries, made with the `zip` crate.
- The JPEG copy is full size, made when asked, for HEIC and DNG only.
- One change in three waves: S1 and S4 first, then S3, then S2's copy.

## Capabilities

### New Capabilities

- `albums`: reading an album back, changing it, and who may do so when a library has several writers.

### Modified Capabilities

None: what was planned here as changes to `accounts` and `write-api` (an album grant, the album operations' read side) is specified under `albums`, which names the routes and operations it needs.

## Impact

- `fotela-index/src/query.rs`, `apply.rs`: album reads and the album timeline.
- `fotela-core/src/view.rs`: list, one album, cover.
- `crates/fotela/src/serve.rs`: the routes, each an entry in `table()` and in `what_each_route_needs_is_exactly_this`.
- `crates/fotela/src/auth.rs`: `decide` learns one new thing, an account that may read one album of a library it has no grant on; every route such an account may reach is marked so in `table()` and in `what_each_route_needs_is_exactly_this`, and the rest answer 404. No handler decides this for itself.
- `fotela-protocol/src/journal.rs`: `album.share`, `album.grant`, `album.revoke` (a format addition, golden tests).
- `web/src/`: the albums screens.
- Tests: two accounts on one library, each deleting the other's uploads; the real-binary harness in `crates/fotela/tests/common/mod.rs`; a headless walk.
- `SCHEMA_VERSION` 8 → 9; three new journal operations; no sidecar field and no existing operation changes.
