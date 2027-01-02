---
title: The index (SQLite)
status: current
last_reviewed: 2027-01-01
applies_to: [crates/fotela-index/src/, crates/fotela-core/tests/equivalence.rs, third_party/libsqlite3-sys/]
---

# The index (SQLite)

## 7. The index (SQLite)

### 7.1 One database file

Plan v1.2 put each library's database in a file of its own, because of "locked libraries". v1.3 dropped that feature, so separate files had only costs left:

- A timeline across libraries needs `ATTACH` plus `UNION`, which makes both queries and paging more complex.
- By default SQLite attaches at most 10 databases. A family of several people, each with a private library, plus shared libraries, comes close to that limit (the limit was never checked, because the design no longer needs `ATTACH`).

So it is a single `db/index.db` (under the cache folder when `FOTELA_CACHE` is set, §29.3), and the tables that belong to a library have a `library_id`. Deleting a library would delete rows (there is no command that deletes a library yet). The database is only a cache, so it does not need the property "deleting the file deletes the library". In an encrypted data directory the whole database is encrypted, with a key derived from the system key [A4] (no command opens one yet, see [the encrypted mode](encrypted-mode.md)).

**The SQLite in fotela is SQLite3 Multiple Ciphers** (since 2026-12-24): the same SQLite 3.54.1, with a layer that can encrypt the file with ChaCha20-Poly1305. A plaintext library gives it no key, so its `index.db` is an ordinary SQLite file that any SQLite opens. `third_party/libsqlite3-sys/` compiles it in place of the `libsqlite3-sys` crate, through `[patch.crates-io]`; its README says what moves together when `rusqlite` is updated. What to know:

- **An index is opened through an `IndexFile`**, which is a path and either a key or none; `Instance` makes the one of its data directory. The rebuilt copy, `index.db.rebuild` or `index.db.refresh`, has the same key, and a file under another key, or a plain one, cannot be taken into an encrypted index.
- **Plain SQLite accepts a key without an error and writes in the clear.** So a build without the cipher refuses to open an encrypted index, a new one is looked at on the disk before it has a row, and `cipher_tests.rs` fails when a build has plain SQLite in it, as it would after an update of `rusqlite` that leaves the patch behind.
- **An index that is not under its key counts as missing**, and is built again: it is a cache. That goes for a plain one in an encrypted data directory too.
- **The write-ahead log is encrypted, and `index.db-shm` is not.** That file holds page numbers and checksums of the log, no rows.
- **What it costs** (release, 113 MB, one Mac, 2026-12-25): opening takes as long as without a key, since the key is given as it is and not stretched. The check of the whole file when a writer opens it took 0.19 s in place of 0.045 s.
- **Temporary files are never written** (`SQLITE_TEMP_STORE=3`), since they would not be encrypted: temporary tables and large sorts stay in memory, in every library.

### 7.2 Schema

Below is the text of `crates/fotela-index/src/schema.sql` as it was at version 15 (what version 16 added for the family is described under "People linked to family members" below, and is not in the copy; what version 17 added for collect links is described under "Collect links and waiting files" below, and is not in the copy either; nor is what version 18 added, described under "What importers from other services recorded" below; nor is `asset_place` of version 20, described under "Where photos were taken" below; nor are the two tables of version 21, described under "Photos kept together" below; nor is `asset_landmark` of version 22, described under "Where photos were taken" below; nor are `face_match` and the view `face_person` of version 23, described under "Faces matched to a person" below); `SCHEMA_VERSION` (`fotela-index/src/lib.rs`) is 23, and `user_version` records it. `Index::open` sets `journal_mode = WAL`, `foreign_keys = ON` and `synchronous` (`FULL`, or `OFF` when `Tuning.durable` is off, which only tests and benchmarks do), and runs `quick_check`; a file that fails it, or has another `user_version`, counts as no index and is rebuilt. A rebuild writes a new file with `journal_mode` and `synchronous` both `OFF`, flushes it once, and renames it over `index.db` (`Instance::rebuild_index`). `Index::open_read_only` sets nothing.

```sql
CREATE TABLE library (
  library_id   TEXT PRIMARY KEY,
  slug         TEXT NOT NULL UNIQUE,
  name         TEXT NOT NULL,
  applied_seq  INTEGER NOT NULL DEFAULT 0,     -- journal applied up to here
  faces        INTEGER NOT NULL DEFAULT 0,     -- faces.enable: the library's face switch, 0 or 1
  face_model   TEXT                            -- faces.model as written; NULL until a record names one
) STRICT;

CREATE TABLE asset (
  asset_id        TEXT PRIMARY KEY,
  library_id      TEXT NOT NULL REFERENCES library,
  sidecar_key     TEXT NOT NULL,               -- fixed at creation
  imported_at     TEXT NOT NULL,
  -- effective values, resolved by source priority (user > exif)
  captured_local  TEXT,                        -- wall clock, for display
  captured_offset INTEGER,                     -- minutes from UTC, nullable
  sort_ts         INTEGER NOT NULL,            -- for ordering, UTC milliseconds
  width INTEGER, height INTEGER, orientation INTEGER,
  rotation INTEGER,                            -- a video's quarter turn, degrees clockwise
  duration_ms INTEGER,
  lat REAL, lon REAL,
  camera_make TEXT, camera_model TEXT,
  -- a picture's lens and exposure, as its sidecar has them
  lens_model TEXT, focal_length_mm REAL, focal_length_35mm INTEGER, f_number REAL, exposure_time TEXT,
  iso INTEGER, exposure_bias_ev REAL,
  content_identifier TEXT,                     -- Apple's, shared by the halves of a Live Photo
  title TEXT, description TEXT,
  favorite    INTEGER NOT NULL DEFAULT 0,
  trashed_at  TEXT,
  rating      INTEGER,                         -- 1 to 5, the user's; NULL when not rated
  UNIQUE (library_id, sidecar_key)
) STRICT;
CREATE INDEX asset_timeline ON asset (library_id, trashed_at, sort_ts DESC, asset_id);
-- months by the local wall clock, and one month in pages
CREATE INDEX asset_local ON asset (library_id, trashed_at, captured_local DESC, asset_id);
CREATE INDEX asset_content_identifier ON asset (library_id, upper(content_identifier))
  WHERE content_identifier IS NOT NULL;
-- the favourites in collection order
CREATE INDEX asset_favorite ON asset (library_id, captured_local DESC, sort_ts DESC, asset_id)
  WHERE favorite = 1 AND trashed_at IS NULL;

CREATE TABLE blob (
  library_id   TEXT NOT NULL,
  content_hash TEXT NOT NULL,
  asset_id     TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  role         TEXT NOT NULL,
  locator      TEXT NOT NULL,
  size         INTEGER NOT NULL,
  mime         TEXT NOT NULL,
  original_name TEXT,
  PRIMARY KEY (library_id, content_hash)       -- deduplication within a library
) STRICT;
CREATE INDEX blob_asset ON blob (asset_id);

-- every layer of every overridable field
CREATE TABLE asset_field (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  name     TEXT NOT NULL,
  source   INTEGER NOT NULL,                   -- 0 ML, 1 EXIF, 2 user
  value    TEXT NOT NULL,                      -- JSON
  model    TEXT,                               -- ML only
  PRIMARY KEY (asset_id, name, source)
) STRICT;

-- a merged asset's old id, kept so journal references still resolve
CREATE TABLE asset_alias (
  alias_id    TEXT PRIMARY KEY,
  library_id  TEXT NOT NULL,
  asset_id    TEXT NOT NULL,
  sidecar_key TEXT NOT NULL
) STRICT;

CREATE TABLE tag (
  tag_id     INTEGER PRIMARY KEY,
  library_id TEXT NOT NULL,
  name       TEXT NOT NULL,
  fold       TEXT NOT NULL,                    -- case-folded comparison key
  UNIQUE (library_id, fold)
) STRICT;
CREATE TABLE asset_tag (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  tag_id   INTEGER NOT NULL REFERENCES tag,
  source   INTEGER NOT NULL,
  PRIMARY KEY (asset_id, tag_id)
) STRICT;
-- the assets of one tag
CREATE INDEX asset_tag_tag ON asset_tag (tag_id, asset_id);

CREATE TABLE album (
  album_id   TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  title      TEXT NOT NULL,
  shared     INTEGER NOT NULL DEFAULT 0,        -- album.share: shown to the accounts and groups in album_grant
  shared_at  TEXT,                              -- ts of the record that last turned sharing on
  changed_at TEXT,                              -- ts of the last record that changed the album
  changed_by TEXT                               -- its actor
) STRICT;
CREATE TABLE album_asset (
  album_id TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  PRIMARY KEY (album_id, asset_id)
) STRICT;
-- the accounts (album.grant, album.revoke) and groups (album.grant_group, album.revoke_group) an
-- album is shown to while album.shared is on
CREATE TABLE album_grant (
  album_id   TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  kind       TEXT NOT NULL,                     -- 'account' or 'group'
  grantee    TEXT NOT NULL,                     -- the account id or the group id
  level      TEXT NOT NULL,
  granted_at TEXT NOT NULL,                     -- ts of the record that gave it; kept when given again
  PRIMARY KEY (album_id, kind, grantee)
) STRICT;
CREATE INDEX album_grant_grantee ON album_grant (kind, grantee, album_id);
-- accounts that left an album (album.leave): not shown it, whatever grant, until album.grant names them
CREATE TABLE album_left (
  album_id   TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  account_id TEXT NOT NULL,
  PRIMARY KEY (album_id, account_id)
) STRICT;

-- the people of a library (person.create, .rename, .merge, .delete)
CREATE TABLE person (
  person_id  TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  name       TEXT NOT NULL,                    -- trimmed
  changed_at TEXT NOT NULL,                    -- ts of the last record that changed the person
  changed_by TEXT NOT NULL                     -- its actor
) STRICT;
-- a person merged into another (person.merge): the old id stands for to_id,
-- always a person, so an alias is never a chain; deleting to_id removes it
CREATE TABLE person_alias (
  from_id TEXT PRIMARY KEY,
  to_id   TEXT NOT NULL REFERENCES person ON DELETE CASCADE
) STRICT;
CREATE INDEX person_alias_to ON person_alias (to_id);
-- what a person decided about a face, the face being its asset and its box
-- (face.assign, face.reject, face.clear); a face is assigned to one person at most
CREATE TABLE face_decision (
  asset_id  TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
  person_id TEXT NOT NULL REFERENCES person ON DELETE CASCADE,
  verdict   TEXT NOT NULL CHECK (verdict IN ('assign', 'reject')),
  PRIMARY KEY (asset_id, x, y, w, h, person_id)
) STRICT;
CREATE UNIQUE INDEX face_assigned ON face_decision (asset_id, x, y, w, h) WHERE verdict = 'assign';
CREATE INDEX face_decision_person ON face_decision (person_id, verdict);
-- faces not to be named: not a face, or a stranger (face.ignore)
CREATE TABLE face_ignored (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
  PRIMARY KEY (asset_id, x, y, w, h)
) STRICT;
-- faces asked about and left for later (face.skip); an assignment, a
-- rejection or ignoring the face ends its skip
CREATE TABLE face_skipped (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
  PRIMARY KEY (asset_id, x, y, w, h)
) STRICT;

CREATE TABLE purged (                          -- content hashes purged for good
  library_id TEXT NOT NULL, content_hash TEXT NOT NULL,
  times INTEGER NOT NULL,                      -- version 19
  PRIMARY KEY (library_id, content_hash)
) STRICT;

CREATE TABLE applied_op (                      -- idempotency keys, recent window
  library_id TEXT NOT NULL, op_id TEXT NOT NULL, seq INTEGER NOT NULL,
  PRIMARY KEY (library_id, op_id)
) STRICT;
CREATE INDEX applied_op_seq ON applied_op (library_id, seq);

-- What `scan` last saw in an external library's folder. A cache of a cache:
-- not derived from sidecars or journal, not in the canonical dump, empty
-- after a rebuild (the next scan then hashes every file once).
CREATE TABLE external_seen (
  library_id   TEXT NOT NULL,
  locator      TEXT NOT NULL,
  size         INTEGER NOT NULL,
  modified_ns  INTEGER NOT NULL,
  content_hash TEXT NOT NULL,
  PRIMARY KEY (library_id, locator)
) STRICT;

-- What the watcher has dealt with in a watched folder. A cache like
-- external_seen: not derived from sidecars or journal, not in the canonical
-- dump, empty after a rebuild (every file is then read once more and found
-- to be in the library already).
CREATE TABLE watch_seen (
  dir          TEXT NOT NULL,   -- the watched folder, as written in watch.json
  path         TEXT NOT NULL,   -- relative to dir, '/' separators
  size         INTEGER NOT NULL,
  modified_ns  INTEGER NOT NULL,
  outcome      TEXT NOT NULL,   -- imported | duplicate | skipped | failed
  reason       TEXT,
  content_hash TEXT,
  PRIMARY KEY (dir, path)
) STRICT;

-- Watched folders that were gone through completely once. A cache like
-- watch_seen, and empty after a rebuild with it: until the row is there, a
-- file of the folder may be an old one met again, and restores nothing from
-- the trash.
CREATE TABLE watch_baseline (
  dir TEXT PRIMARY KEY
) STRICT;

-- What changed and since when (feed.rs). A cache like external_seen: not in
-- the canonical dump, since a rebuild stamps in another order than live
-- changes did; a rebuilt index refuses every position given before.
CREATE TABLE feed_head (
  library_id TEXT PRIMARY KEY,
  rev        INTEGER NOT NULL                  -- the last stamp given
) STRICT;
CREATE TABLE feed_change (
  library_id TEXT NOT NULL,
  kind       INTEGER NOT NULL,                 -- 0 asset, 1 album
  id         TEXT NOT NULL,                    -- kept when the thing is gone
  rev        INTEGER NOT NULL,                 -- of its latest change
  PRIMARY KEY (library_id, kind, id)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX feed_change_rev ON feed_change (library_id, rev);
CREATE TABLE feed_open (                       -- one per library per writable open
  n          INTEGER PRIMARY KEY,
  library_id TEXT NOT NULL,
  open_id    TEXT NOT NULL,
  first_rev  INTEGER NOT NULL,
  UNIQUE (library_id, open_id)
) STRICT;
```

For the fields a user can override (`title`, `description`, `captured`, `gps`, `rating`), the value of every layer is in `asset_field`; `rating` has only the user's. The `asset` table holds the effective value, resolved as "user > EXIF". The other columns come straight from the sidecar.

**How `sort_ts` is computed**: with a time zone offset, the time is converted to UTC; without an offset, the local time is used as if it were UTC; when no capture time can be read, `imported_at` is used. It is only for ordering; the display always uses `captured_local`.

**The tables after `applied_op` are caches outside the canonical dump** (`dump.rs`): `external_seen` (what `scan` last saw, §24), `watch_seen` and `watch_baseline` (watched folders, §26), `asset_place` and `asset_landmark` (where photos were taken, below), `face_match` (faces matched to a person, below), and `feed_head`, `feed_change` and `feed_open` (the changes feed, `feed.rs`, §31). They are not a function of sidecars and journal, so the equivalence test, which compares dumps, does not compare them. After a rebuild `external_seen`, `watch_seen`, `watch_baseline`, `asset_place`, `asset_landmark` and `face_match` are empty, and every feed position given before is refused (§31). Only `put_sidecar`, `apply_record`, `put_places`, `put_landmarks` and `clear_looked` stamp `feed_change`.

**Months** (`query.rs`, version 7): a dated asset's month is that of its wall-clock capture time (`captured_local`), not of `sort_ts`, which is UTC: a photo taken at 23:30 on 31 October at −04:00 is in October and one at 00:10 on 1 November at +09:00 in November, though the second was taken earlier. `months` reads `asset_local` in order and counts the runs of `substr(captured_local, 1, 7)` in Rust (grouping in SQL would sort every row); its counts add up to the dated count of `timeline_counts`. `month` reads one month in pages ordered `(captured_local DESC, asset_id)`, the cursor being those two values. Both read `asset_local` without a sort (`EXPLAIN QUERY PLAN` tests). At 100,000 synthetic assets (release, 2026-12-01) the list of 264 months took 53–63 ms and a page of 500 about 1.5 ms. Rows carry `width`, `height`, `orientation` and `rotation` so that the shown proportions can be worked out above the index (`fotela_media::shown_aspect`). Going from 6 to 7 rebuilds an existing index the first time it is opened, so an external library's next `scan` hashes every file again and the changes feed's positions are answered 410 once (as for any schema change).

**Collections** (`query.rs`, version 8, OpenSpec `web-organise`): `collection` reads a page of one album, tag, the favourites or the undated, all not in the trash: first the dated, by `(captured_local DESC, asset_id)`, then the undated, by `(sort_ts DESC, asset_id)`; the cursor names which half it is in (`Dated` or `Undated` in `CollectionCursor`, `d.…`/`u.…` at the interface, §31), so a page may end among the dated and the next start among the undated. The filter is one `EXISTS` on `album_asset` or `asset_tag` (the tag as the journal folds it), or `favorite = 1`. Version 8 added two indexes for it: `asset_favorite`, partial on `favorite = 1 AND trashed_at IS NULL` in the timeline's order, which the favourites read names with `INDEXED BY` (without it SQLite chose `asset_local` and walked the whole library), and `asset_tag_tag (tag_id, asset_id)`, so that the tag list and a tag's members are not a scan of `asset_tag`. `collection_ids` gives every id in the same order (the page's select-all); `albums` lists a library's albums by folded title with the count not in the trash and the first item as cover, `tags` the tags some asset not in the trash carries, with counts. None of these were timed at 100,000 assets. Going from 7 to 8 rebuilds an existing index the first time it is opened, with the costs named above for 6 to 7.

**Album sharing** (`apply.rs`, `query.rs`, version 9, OpenSpec `share-albums`; rules in [accounts](accounts.md)). The `album` table gained `shared` (`album.share`; 0 or 1), `changed_at` and `changed_by`; `album_grant` holds the accounts an album is shown to (`album.grant` inserts or replaces the level, `album.revoke` deletes the row). The grants are in the index and not in the account document, and `ON DELETE CASCADE` removes them with the album, so an album id used again starts with none. Switching sharing off keeps the rows. `changed_at` and `changed_by` are the `ts` and `actor` of the last record that created, renamed, added to, removed from, shared, granted on or revoked on the album, and only of a record that took effect (a missing album changes nothing). `album.grant` and `album.revoke` are `invalid` on replay when the account id is not an account id, and `album.grant` when the level is not `reader`; they do not check that the account exists, because replay keeps any grant. Each of the three stamps the album in the changes feed. The queries are `album_by_id`, `album_library`, `album_shown`, `shown_albums` (the albums shown to an account, across libraries), `asset_shown` (the asset is not in the trash and is in a shown album; the id of a merged asset counts as the asset it was merged into) and `albums_shown_holding`. Going from 8 to 9 rebuilds an existing index the first time it is opened.

**Albums shown to groups, and left** (`apply.rs`, `query.rs`, version 15, OpenSpec `family-and-friends`; rules in [accounts](accounts.md) 27.10). `album_grant` holds a grantee of one of two kinds, `account` or `group`, in `kind` and `grantee` (the primary key is `album_id, kind, grantee`; the second index is on `kind, grantee, album_id`); `album.grant_group` and `album.revoke_group` insert, replace and delete the `group` rows as `album.grant` and `album.revoke` do for `account` rows, and are `invalid` on replay when the group id is not a group id, `album.grant_group` also when the level is not `reader`. A row also says when it was given, `granted_at` (the `ts` of the record), which giving it again keeps. `album.shared_at` is the `ts` of the record that last turned sharing from off to on (switching it on again while on keeps it). `album_left` holds the accounts that left an album (`album.leave` inserts, once; the primary key is `album_id, account_id`; it goes with the album). A grant applies to an account when it names the account or one of the groups the caller passes, and the account is not in `album_left` for the album; `album.grant` naming an account that left deletes its `album_left` row and its old `account` grant, so that the grant is new, with a new `granted_at`. A `group` grant does not undo a leave. The queries that said "shown" take the account's groups: `shown_albums_to` (each album with when it became shown to the account: the later of `shared_at` and the earliest `granted_at` of the grants that show it), `album_shown_to`, `asset_shown_to` and `albums_shown_holding_to`; the older names ask with no groups. The group ids come from the account document, which the index does not read: `serve` passes them in (`Auth::groups_of`). A group is not checked on replay, because it may have been removed since. The three operations stamp the album in the changes feed, and `album.leave` of an album that does not exist counts as a skipped reference. All of it is in the canonical dump. Going from 14 to 15 rebuilds an existing index the first time it is opened.

**People linked to family members** (`apply.rs`, `query.rs`, version 16, OpenSpec `family-and-friends`; [family](family.md), [faces](faces.md)). `person` has a column `member_id TEXT`, null for a person who is no member of the family, and a partial index `person_member` on it, `WHERE member_id IS NOT NULL`. `person.link` sets it and `person.unlink` sets it to null, both for the person the id resolves to (through `person_alias`), and stamp the person (`changed_at`, `changed_by`) as the other person operations do. A person that does not exist is a skipped reference, and a `member_id` that is no ULID is `invalid` on replay. The member is not looked up: `family.json` is not read by the index (the server reads it, as it reads the account document), so a link may name a member removed since; the people list shows no `member` for it. `person.merge` keeps the survivor's member and takes the merged person's when the survivor has none; deleting a person takes the column with the row. `PersonRow` carries `member_id`; `persons_of_member` gives `(library, person)` for a member in every library, and `members_of_library` the members linked to anyone in a library, each once (what the family's reading rule adds to a reader's own family). The column is in the canonical dump. Going from 15 to 16 rebuilds an existing index the first time it is opened.

**Collect links and waiting files** (`apply.rs`, `query.rs`, `detail.rs`, version 17, OpenSpec `family-and-friends`; [collect-links](collect-links.md)). A new table `album_collect` has one row per collect link ever made (`link_id` primary key, `library_id`, `album_id`, `ends` (RFC 3339, null: never), `on_`, `review`, `guests_see`, `removed`, `changed_at`, `changed_by`), with an index on `album_id`; it has no foreign key, so a row outlives its album. `album.collect` inserts the row or replaces its state, and first marks every other link of the album removed; it is a skipped reference on replay when the album does not exist or the link was removed or is another album's or library's, so an id never works again, and a live submission of any of the three is refused. `album.collect_remove` sets `removed` of a live link and is a skipped reference otherwise; live, it is refused when the album does not exist. `album.delete` sets `removed` on its links, so an album made later with the same id does not get them back. Both stamp the album in the changes feed, and `album.collect` also sets the album's `changed_at` and `changed_by`. The `asset` table gained `waiting` (0 or 1, default 0), `guest_link`, `guest_id` and `guest_name` (all null for an asset that came by no link), and a partial index `asset_guest` on `(guest_link, guest_id)` where `guest_link` is not null. `asset.guest` sets the four columns and `asset.release` sets `waiting` to 0; each is a skipped reference for an asset that does not exist, and each stamps the asset in the changes feed (the feed reports a waiting asset gone until it is let in). `asset.trash` and `asset.restore` do not touch `waiting`, so a waiting file that was left out and restored waits again.

Every read of assets adds `waiting = 0`: the timeline and its counts, the months, collections (and the albums' counts), tags, the counts of people, the albums shown to accounts, and the face candidates; `trash` and `trash_count` take `with_waiting` and list waiting files only for a writer. The new queries are `collect_link` (a link by id, removed or not), `album_collect_link` (the album's link that is not removed), `waiting_in_album` (the album's links' files that wait and are not in the trash, oldest first), `guest_assets` (what one guest added through one link, not in the trash, with the mime, content hash and orientation that give the thumbnail's version), `collect_usage` (how many files came through a link, and their bytes, the trash included) and `asset_waiting`. `asset_detail` has `waiting` and `guest_name`. The canonical dump has the four columns and `album_collect`, so `equivalence`, which generates the four operations, holds live equal to rebuilt. The bump from 16 to 17 rebuilds an existing index the first time it is opened.

**What importers from other services recorded** (`brought.rs`, `query.rs`, version 18; [import-sources](import-sources.md)). Two new tables. `brought_asset` (`asset_id`, `actor`, `what`, `detail`; the four are the primary key) holds that an importer, an actor `takeout` or `migrate:<source>`, recorded a tag (`detail` is the folded tag), a field (its name), a favourite or an album (its id) on an asset; its rows go with the asset. `brought_album` (`library_id`, `actor`, `album_id`) holds that an importer made an album, and keeps the row when the album is deleted. `apply_record` fills both for a valid record of an importer. A later removal by anyone leaves them, so that an importer that runs again does not record the same thing a second time. A new index `blob_named` on `blob (library_id, original_name, size)` serves `blobs_named`, which finds a file the library has by name and size, in the trash too. `brought_on` and `brought_album` read the tables. Both are in the canonical dump. Going from 17 to 18 rebuilds an existing index the first time it is opened.

**People and faces** (`apply.rs`, `query.rs`, versions 10 to 12, OpenSpec `face-clustering`; the operations in [the on-disk format](../reference/on-disk-format.md) §5.4). These tables hold only what a person decided, never what a model computed about a face. A face is its asset and its box (`x`, `y`, `w`, `h`, in 1/10000 of the displayed picture), never a model's identifier, so that a decision can outlive the model that found the face.

- `person` holds a library's people. `name` is the record's name trimmed (the record keeps it as written). `changed_at` and `changed_by` are the `ts` and `actor` of the last record that created, renamed, merged into, assigned to, rejected for or cleared for the person, including one whose faces were all gone. `person_id` is the primary key across libraries, as `album_id` is: the first `person.create` of an id wins, and a live `person.create` is refused when the id is taken in any library.
- `person_alias` maps the id of a merged person to the person it was merged into. `to_id` is always a person, never another alias: a merge first points the aliases of the merged person at the survivor. So one lookup resolves an id (`existing_person`), and a chain of merges cannot loop. Merging a person into themselves, also through an alias, changes nothing. A `person.create` of an alias id is ignored, because the id stands for the survivor. Deleting a person removes the aliases that point to them (`ON DELETE CASCADE`), so those ids can be created again.
- `face_decision` holds one row per face and person, with the verdict `assign` or `reject`. The partial unique index `face_assigned` allows at most one `assign` per face. `face.assign` to P removes the face's assignment to anyone else and replaces P's rejection. `face.reject` replaces P's assignment, and `face.clear` removes P's row. `person.merge` moves every row of the merged person to the survivor. Where one of the two assigned a face and the other rejected it, the assignment is kept. Where both rejected it, one rejection is kept.
- `face_ignored` holds the faces not to be named (`face.ignore` with `value` true inserts, false deletes). Ignoring a face leaves its decisions as they are.
- `face_skipped` (version 12, 2026-12-07) holds the faces skipped, to be asked again later (`face.skip` with `value` true inserts, false deletes). A skip leaves the face's decisions as they are; `face.assign` and `face.reject` (once the person resolves) and `face.ignore` with `value` true delete the face's row, so a decision ends the skip. `face.clear` and `face.ignore` false do not bring it back.
- `library.faces` is the face switch (`faces.enable`). The last record wins, and it is 0 until a record switches it on.
- `library.face_model` is the face model (`faces.model`, version 11). The last record wins, and it is NULL, the default model, until a record names one. It holds the value as written, a model this build does not know included: what a value means is decided where it is used, not in the index.
- The rows go with what they belong to through `ON DELETE CASCADE`: with the person (`person.delete`) and with the asset (`asset.purge`). That is why the live index equals a rebuilt one, where the purged asset is no longer there to name. Asset ids are resolved through `asset_alias`, as for every other operation. A record that names a person or asset that does not exist counts as a skipped reference.
- **People are not in the changes feed yet.** None of these eleven operations stamps `feed_change`, so a client that follows the feed sees no change of a person or a face. Adding them is left to the change that gives clients people.

The queries are `persons` (by name case-folded, with the number of faces assigned on assets not in the trash), `face_decisions` (every decision, ignored face and skipped face of a library, assets in the trash included: what clustering must keep to), `face_decisions_on` (the same for some assets; a merged asset's old id answers for the asset it was merged into) and `face_settings` (the face switch and the face model, the defaults for a library that does not exist). Since the face routes (no schema change): `face_candidates` (the photos faces are looked for on: a library's assets not in the trash whose primary file is an image, newest first, with the primary file's content hash, orientation, stored width and height, and when it was taken), `person_covers` (each person's largest assigned face on an asset not in the trash), `has_person` and the collection `Person` (the assets with a face assigned to a person, a merged id standing for the survivor, in collection order and not in the trash). Going from 9 to 10, from 10 to 11 and from 11 to 12, rebuilds an existing index the first time it is opened.

For [photo workers](workers.md) (no schema change): `photos_by_arrival(conn, lib)` gives the photos by `imported_at`, newest first, those of one second by asset id.

For search (the semantic-search change, no schema change): `search_candidates(conn, lib, &Filters)` gives the photos a search may answer with, newest first, each with its primary file's content hash and orientation: the same photos as `face_candidates` (the `photos!` predicate the two share: not in the trash, not waiting, the primary file an image), narrowed by every filter that is set, all of which must hold: `from` and `to` (whole days of `captured_local`, which leaves out a photo with no date), `person` (a face assigned, a merged id standing for the survivor), `album`, `tag` (case-folded) and `favorite`. Every value is bound, never written into the statement. Search vectors are not in the index: they are a cache under `derived/` (storage.md, `VectorStore`).

**Ratings** (`apply.rs`, version 13, OpenSpec `web-icloud-look`): `asset.rating` is the effective `rating` field, set by `field.set` and emptied by `field.clear` through `resolve_asset`, as for a title. A value other than an integer from 1 to 5 is refused live and `invalid` on replay. `asset_detail` reads it, and the canonical dump compares it. The bump from 12 to 13 is also what keeps a build that does not know `rating` from sharing an index with one that does: each rebuilds an index the other made (see [the on-disk format](../reference/on-disk-format.md) §5.4). Going from 12 to 13 rebuilds an existing index the first time it is opened.

**Lens and exposure** (version 14, 2026-12-10): the asset's `lens_model`, `focal_length_mm`, `focal_length_35mm`, `f_number`, `exposure_time`, `iso` and `exposure_bias_ev` are the sidecar's `exif` keys of the same names (extractor 5), written by `put_sidecar` alone; no journal operation changes them. They are in the canonical dump and answered in an asset's detail (`detail.rs`). Going from 13 to 14 rebuilds an existing index the first time it is opened.

**How often a content was purged** (version 19, 2026-12-25): `purged.times` counts the `asset.purge` records that name the content, since it may be imported again after a purge. `times_purged` gives it to the store with every new original (`NameHint::purged`) and to `Stores::find_original`; the plaintext store does not use it. A store that names an original by its content needs it, so that a name is not used again after a purge.

There is no full-text search table yet. The plan is an FTS5 table filled from the tables above; it would not be a new truth.

**Photos kept together** (`similar.rs`, `apply.rs`, version 21, OpenSpec `similar-photos`). `distinct_set` has one row per `asset.distinct` decision (`library_id`, `distinct_id`, and `seq`, `at` and `actor` of the record that made it) and `distinct_asset` its photos, two or more. A decision is stored as a set under its id, not as pairs, so that it can be shown as it was made. A record with an id that is there replaces the set; one that names fewer than two photos that exist leaves none. A purge takes the photo out of its sets and removes those left with one, which is what a rebuild arrives at, as the photo was never there then. `distinct_sets` lists the decisions, and `distinct_about` gives the journal number of the last one that holds two or more of some photos. The assets are not stamped in the changes feed: no answer about an asset says anything of this. `similar_photos` is what the search for similar photos reads: the library's pictures that are neither in the trash nor waiting, with the capture time as the file records it (`asset_field`, source 1), not as a person corrected it.

**Where photos were taken** (`place.rs`, version 20, OpenSpec `place-names`; [place names](place-names.md)). A table `asset_place` has one row per looked-up asset: `asset_id` (primary key), `library_id`, the position it was found for (`lat`, `lon`), `file` (the border file's id) and `town`, `region` and `country` (rows of that file, all null where nothing holds the position). It is a cache outside the canonical dump, filled by the worker in `serve` after the photos are there, not by `put_sidecar` or `apply_record`; a purge deletes the asset's row. A row counts only while the asset has that position and that file is the one open. `put_places` and `clear_looked` stamp the asset in the changes feed when it has a name or had one. Going from 19 to 20 rebuilds an existing index the first time it is opened. Version 22 (OpenSpec `landmark-names`) added `asset_landmark`, the same for the landmark file, with `landmark` and `sight` (rows of that file) in place of `town`, `region` and `country`; `put_landmarks` fills it. Which of the two tables is meant is `Looked`.

**Faces matched to a person** (`face_match.rs`, version 23, OpenSpec `recognise-without-asking`; [faces](faces.md#matches)). `face_match` has one row per face fotela matched to a named person by itself: the asset and the box (primary key), `library_id`, `person_id` and the similarity in millionths. A cache outside the canonical dump, written by the faces worker; a purge and `person.delete` remove rows, `person.merge` moves them. The view `face_person` is whose each face is: those of `face_decision` assigned, and the matches no decision contradicts. A person's photos, their count and the search filter read it; `person_covers` reads `face_decision` alone. `put_face_matches` stamps nothing in the changes feed, as nothing did for a suggestion.

### 7.3 Schema changes

**Built again in place** (`Instance::refresh_index`, `Index::replace_from`): while `serve` runs, the viewer has the index file open, so a rebuilt file cannot be renamed over it. The rows are built into `index.db.refresh` beside it, as a rebuild does but without deleting any file, and taken into the live database in one transaction: a reader sees the rows of before or those of after. The six caches a rebuild leaves empty (`external_seen`, `watch_seen`, `watch_baseline`, `asset_place`, `asset_landmark`, `face_match`) stay, and the feeds get a new open, so a position given before is refused (§31). `every_table_is_replaced_or_known_to_stay` fails when a table is added and named in neither list. Only putting back from a backup uses it (§34.6 of [backup](backup.md)). At 100,000 synthetic assets and 100,001 journal records it took 11.8 s, where a rebuild took 9.5 s (release, 2026-12-18); reads go on meanwhile, and changes wait.

The database is a cache, so **there are no migration scripts**. When `user_version` differs from what the program expects, the index is simply rebuilt. This needs the rebuild to be fast enough; see the performance targets in §8.2.

---

