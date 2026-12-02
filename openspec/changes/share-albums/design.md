# Design

## Context

Checked against `main` at `f11722e` (2026-12-02).

What already holds, without this change:

- **Several writers per library.** `meta/system/accounts.json` gives each account its own list of grants (`reader`, `writer`, `owner`, `fotela-protocol/src/accounts.rs`); nothing limits how many accounts hold `writer` on one library.
- **A writer may trash anyone's asset.** `POST /api/v1/libraries/{slug}/ops` needs `writer`; `asset.trash` has no notion of who uploaded what; the record's `actor` is `user:<account_id>` (`auth::Identity::actor`).
- **A reader is refused with 403, an ungranted library is 404**, decided only in `auth::decide`.
- **Removal takes effect on the next request.** `Auth::identify` reads the account out of the in-memory document on every request; an administrator's change replaces that document in the same writer closure.
- **No one but an administrator changes a grant** (`/api/accounts*` need `administrator`). `owner` grants nothing more than `writer` today.
- **Albums are read and changed from the page** (`web-organise`): `GET …/albums`, `GET …/assets?album=`, the five `album.*` operations. The cover is the album's first asset in its order.
- **The original is saved byte for byte** from the viewer (`/o/{asset_id}` with `download`).

What does not exist: any way for an account without a grant on a library to see one of its albums; taking an album whole; a JPEG copy; any record in the index of who last changed an album.

## Goals / Non-Goals

**Goals:**

- D23 S1 and S4 hold, checked by tests with several accounts on one library (wave 1).
- An album can be shown to named accounts outside its library, read-only, revoked on the next request (wave 1).
- An album can be taken whole as one archive of originals (S3, wave 2).
- A full-size JPEG copy of a HEIC or DNG original, labelled as a copy (S2, wave 3).

**Non-Goals:**

- Links for people without an account (`share-links`).
- Any level on a library given by anyone but an administrator; delegation.
- A chosen cover; hiding an album from a member; an outside account adding to an album; a per-album owner.
- Faces (`face-clustering`).

## Decisions

Each was settled with the user on 2026-12-02 unless marked *(leader)*.

**1. Album sharing is three new journal operations**, not fields in the account document.

```json
{"op": "album.share",  "args": {"album_id": "…", "shared": true}}
{"op": "album.grant",  "args": {"album_id": "…", "account_id": "<26-char account id>", "level": "reader"}}
{"op": "album.revoke", "args": {"album_id": "…", "account_id": "<26-char account id>"}}
```

Reason: the grant lives and dies with the album. `album.delete` drops its rows in the index in the same transaction, and an album id (made by the page) that is created again later starts with no grant, which a grant in `accounts.json` could not promise without a second write that a crash can split. The journal also names who shared, as every record names its actor.

This is a format addition (design §11 allows new operations; no existing operation, sidecar field or record field changes). An older build parses an unknown operation as `Ok(None)` and skips it, so it shows nothing to anyone: it fails closed. Golden tests in `fotela-protocol` pin the three operations' `args`.

- `level` is carried now and only `"reader"` is accepted (*user*): a later level needs no new operation. Validation refuses any other value with 400; replay of a record with another value counts it invalid and skips it.
- A grant names an account by `AccountId`. The route refuses a grant to an account that does not exist or is disabled (400 `no such account`); replay does not look at the account document (the index cannot), so a grant to an account disabled later stays in the index and is harmless: a disabled account cannot be identified.
- `album.grant` to an account already named, and `album.revoke` of an account not named, change nothing and are not errors (as `album.add` of an asset already there).
- The switch and the list are independent: switching off keeps the list, switching on restores exactly it.

**2. The index** *(leader)*: `album` gains `shared INTEGER NOT NULL DEFAULT 0`, `changed_at TEXT`, `changed_by TEXT`; a new table

```sql
CREATE TABLE album_grant (
  album_id   TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  account_id TEXT NOT NULL,
  level      TEXT NOT NULL,
  PRIMARY KEY (album_id, account_id)
) STRICT;
CREATE INDEX album_grant_account ON album_grant (account_id, album_id);
```

`changed_at`/`changed_by` are the `ts` and `actor` of the last record that created, renamed, added to, removed from, shared, granted or revoked on the album. All three new operations stamp the album in the changes feed. `SCHEMA_VERSION` 8 → 9 (a rebuild; no migration). The canonical dump includes the new columns and table, so the equivalence test covers them.

**3. A new kind of route need: `Shown(Where)`**, named `reader or shown` in `debug routes`. It admits whoever `Reader` admits, and also a member account with no grant on the library when the album or asset the request names is **shown** to it: in an album with `shared = 1`, a grant naming the account, and (for an asset) the asset not in the trash. The decision is made in `auth::decide` from what the guard looked up, as for every route; no handler decides it.

- `Where::Album`: the `album_id` path parameter; its library is the album's.
- Routes changed from `Reader(Asset)` to `Shown(Asset)`: `GET /t/{asset_id}/{edge}`, `GET /o/{asset_id}`, `GET /api/v1/assets/{asset_id}`. Every other route keeps its need, so an account that only has album grants gets 404 for every library route (timeline, months, albums, trash, changes, ops, uploads), and `GET /api/v1/libraries` does not list the library.
- `decide` answers `Allow` for a library grant and a new `AllowShown` when only an album grant admits; the guard puts `Access::Library` or `Access::Shown` in the request's extensions beside the identity. A handler may shape its answer by that value (and by nothing else about who asks).
- A change sent through an album grant goes to a library route and is answered **404**, not 403: answering 403 would say the library exists. (This replaces the proposal's "403" for that scenario.)
- `?trash=1` on a thumbnail through `AccessShown` finds nothing: a trashed asset is not shown, and the guard already said 404 for it.

**4. New routes** (all `GET`, from the page or a device):

| Route | Needs | Answer |
| --- | --- | --- |
| `/api/v1/shared` | session | `{"albums": [AlbumSummary…]}`: every album with sharing on that names the account, across libraries, by title. Without `shared`/`people` (they are the members' business). |
| `/api/v1/albums/{album_id}` | reader or shown | One `AlbumSummary`. Through a library grant it also has `shared` and `people`. |
| `/api/v1/albums/{album_id}/assets?after=&limit=` | reader or shown | A page of the album, in the order of `…/assets?album=`. |
| `/api/v1/albums/{album_id}/archive` | reader or shown | Wave 2, decision 6. |
| `/api/v1/assets/{asset_id}/jpeg` | reader or shown | Wave 3, decision 7. |
| `/api/v1/people` | session | `{"people": [{"account_id", "name"}]}`: every enabled account but the one asking, by name. No login, role or grant (*user*). |

Page paths added: `/shared`, `/shared/{album_id}`, `/shared/{album_id}/{asset_id}`.

**5. What a member sees of sharing**: `GET /api/v1/libraries/{slug}/albums` and `GET /api/v1/albums/{album_id}` (through a library grant) gain `shared` (bool, always present), `people` (`[{"account_id", "name"}]`, by name; an id no longer in the document is listed with `name` = the id), and `changed` (`{"by": <name, or the actor text when it is not an account>, "at": <ts>}`, left out for an album never changed since the schema change, which cannot happen after a rebuild). The asset detail through `Access::Shown` lists in `albums` only the albums shown to the account, and has `tags: []` and `favorite: false`: a library's tags and favourites are its members' business *(leader)*.

**6. Taking an album whole** (wave 2): `GET /api/v1/albums/{album_id}/archive` streams a ZIP of stored (uncompressed) entries, written with the `zip` crate (MIT, `default-features = false`), ZIP64 where needed. One entry per file of every asset in the album that is not in the trash, in album order: the primary file and, for a Live Photo, its video half. The entry name is the original's imported name, or `<asset_id>.<ext>` when there is none; a name used twice gets ` (2)`, ` (3)` before the extension. Each entry's time is the asset's local capture time, or its import time when undated. `Content-Disposition: attachment` with the album title and `.zip`. Nothing is written to disk: the archive is made in a blocking thread into a bounded channel that is the response body, so a client that stops reading stops it. A file that cannot be read ends the stream with an error (the archive is then incomplete and the client sees a broken download, never a silently short one).

**7. The JPEG copy** (wave 3): `GET /api/v1/assets/{asset_id}/jpeg` answers a full-size, upright JPEG of the primary file, made when asked, under the same decoder permits as thumbnails, never stored. Only for HEIC (with a decoder) and DNG (with the RAW helper); anything else is 404. The asset detail says `"copy": true` when one can be made. `Content-Disposition: attachment` with the original's name and `.jpg`. The page offers it beside "Download original", labelled as a copy; the default stays the original.

**8. Library grants stay with administrators** (*user*). No delegation, no new field: the scenario "a writer hands a level on → 403" already holds and gets its test.

**9. The cover stays the album's first asset** (*user*). The spec's "cover no longer in the album" scenario says the cover becomes the next first asset.

**10. Who may share: any account that may write the library** (*user*), through the ordinary `ops` route. An account the album is shown to can never change it.

## Risks / Trade-offs

- **The guard reads the index for an account with album grants only.** For a member with a library grant nothing changes; for others one indexed query per request. Thumbnail grids for an outside account make one query per tile, which the `album_grant_account` index and the `album_asset` primary key keep cheap.
- **`SCHEMA_VERSION` bump** means every existing index is rebuilt once on the next open (a few seconds at 100 k assets, `docs/architecture/index.md`).
- **The full-size JPEG copy is CPU and memory heavy** (a 48 MP HEIC decodes to about 150 MB); bounded by the decoder permits that thumbnails share.
- **A new dependency** (`zip`): `cargo deny check` must pass with no new licence; if it would need one, that is the user's decision and wave 2 stops.

## Migration Plan

None for data: new operations, an index rebuild. Rollback: an older build ignores the three operations (shows nothing to outside accounts) and rebuilds its own index on `SCHEMA_VERSION` mismatch.

## Waves

1. Briefs 01–08: operations, index, viewer, guard and routes, tests, page, docs. After wave 1, S1 and S4 hold (D21 tier two's sharing half).
2. Briefs 09–10: the archive route and its button.
3. Briefs 11–12: the JPEG copy and its button.
