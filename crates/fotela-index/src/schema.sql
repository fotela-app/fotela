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
  waiting     INTEGER NOT NULL DEFAULT 0,      -- a guest's file a writer has not let in (asset.guest, asset.release)
  guest_link  TEXT,                            -- the collect link it came through
  guest_id    TEXT,                            -- the guest, a hash of their secret
  guest_name  TEXT,                            -- the name they gave
  UNIQUE (library_id, sidecar_key)
) STRICT;
CREATE INDEX asset_guest ON asset (guest_link, guest_id) WHERE guest_link IS NOT NULL;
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
-- whether the library has a file of this name and size (an import asks it of every file)
CREATE INDEX blob_named ON blob (library_id, original_name, size);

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
-- an album's collect links (album.collect, .collect_remove): one row per link id ever made,
-- kept when removed or when its album is deleted, so that the id never works again
CREATE TABLE album_collect (
  link_id    TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  album_id   TEXT NOT NULL,
  ends       TEXT,                             -- RFC 3339; NULL: never
  on_        INTEGER NOT NULL,
  review     INTEGER NOT NULL,
  guests_see INTEGER NOT NULL,
  removed    INTEGER NOT NULL DEFAULT 0,
  changed_at TEXT NOT NULL,
  changed_by TEXT NOT NULL
) STRICT;
CREATE INDEX album_collect_album ON album_collect (album_id);
-- accounts that left an album (album.leave): not shown it, whatever grant, until album.grant names them
CREATE TABLE album_left (
  album_id   TEXT NOT NULL REFERENCES album ON DELETE CASCADE,
  account_id TEXT NOT NULL,
  PRIMARY KEY (album_id, account_id)
) STRICT;

-- the people of a library (person.create, .rename, .merge, .delete, .link, .unlink)
CREATE TABLE person (
  person_id  TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  name       TEXT NOT NULL,                    -- trimmed
  changed_at TEXT NOT NULL,                    -- ts of the last record that changed the person
  changed_by TEXT NOT NULL,                    -- its actor
  member_id  TEXT                              -- the family member it is (person.link), maybe one no longer in family.json
) STRICT;
CREATE INDEX person_member ON person (member_id) WHERE member_id IS NOT NULL;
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

-- faces fotela matched to a named person by itself (face_match.rs). A cache like
-- external_seen: not in the canonical dump, empty after a rebuild, filled in
-- again by the faces worker, and never what a person said
CREATE TABLE face_match (
  asset_id   TEXT NOT NULL,
  x INTEGER NOT NULL, y INTEGER NOT NULL, w INTEGER NOT NULL, h INTEGER NOT NULL,
  library_id TEXT NOT NULL,
  person_id  TEXT NOT NULL,
  similarity INTEGER NOT NULL,                 -- in millionths
  PRIMARY KEY (asset_id, x, y, w, h)
) STRICT;
CREATE INDEX face_match_person ON face_match (person_id);
CREATE INDEX face_match_library ON face_match (library_id);
-- whose each face is: as somebody named it, or as matched where no decision says otherwise (the
-- face is somebody's, is said not to be theirs, is ignored or skipped, or the person has another
-- face on the photo)
CREATE VIEW face_person AS
  SELECT asset_id, x, y, w, h, person_id, 1 AS named, NULL AS similarity
  FROM face_decision WHERE verdict = 'assign'
  UNION ALL
  SELECT m.asset_id, m.x, m.y, m.w, m.h, m.person_id, 0, m.similarity
  FROM face_match m
  WHERE NOT EXISTS (SELECT 1 FROM face_decision d
                    WHERE d.asset_id = m.asset_id AND d.x = m.x AND d.y = m.y AND d.w = m.w AND d.h = m.h
                      AND (d.verdict = 'assign' OR d.person_id = m.person_id))
    AND NOT EXISTS (SELECT 1 FROM face_decision d
                    WHERE d.asset_id = m.asset_id AND d.person_id = m.person_id AND d.verdict = 'assign')
    AND NOT EXISTS (SELECT 1 FROM face_ignored i
                    WHERE i.asset_id = m.asset_id AND i.x = m.x AND i.y = m.y AND i.w = m.w AND i.h = m.h)
    AND NOT EXISTS (SELECT 1 FROM face_skipped s
                    WHERE s.asset_id = m.asset_id AND s.x = m.x AND s.y = m.y AND s.w = m.w AND s.h = m.h);

-- photos that were seen together and are all to stay (asset.distinct): one row per decision, known
-- by its id, as a purged photo leaves its decisions; one of fewer than two photos is gone
CREATE TABLE distinct_set (
  library_id  TEXT NOT NULL,
  distinct_id TEXT NOT NULL,
  seq         INTEGER NOT NULL,                 -- of the record that made it
  at          TEXT NOT NULL,                    -- its ts
  actor       TEXT NOT NULL,
  PRIMARY KEY (library_id, distinct_id)
) STRICT;
CREATE TABLE distinct_asset (
  library_id  TEXT NOT NULL,
  distinct_id TEXT NOT NULL,
  asset_id    TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  PRIMARY KEY (library_id, distinct_id, asset_id),
  FOREIGN KEY (library_id, distinct_id) REFERENCES distinct_set ON DELETE CASCADE
) STRICT;
CREATE INDEX distinct_asset_asset ON distinct_asset (asset_id);

-- what an importer from another service recorded (actors `takeout` and `migrate:<source>`), kept
-- when a person undoes it, so that the importer does not record it a second time
CREATE TABLE brought_asset (
  asset_id TEXT NOT NULL REFERENCES asset ON DELETE CASCADE,
  actor    TEXT NOT NULL,
  what     TEXT NOT NULL CHECK (what IN ('tag', 'field', 'favorite', 'album')),
  detail   TEXT NOT NULL,                       -- the folded tag, the field's name, '', the album's id
  PRIMARY KEY (asset_id, actor, what, detail)
) STRICT;
CREATE TABLE brought_album (
  library_id TEXT NOT NULL,
  actor      TEXT NOT NULL,
  album_id   TEXT NOT NULL,                     -- kept when the album is gone
  PRIMARY KEY (library_id, actor, album_id)
) STRICT;

CREATE TABLE purged (                          -- content hashes purged for good
  library_id TEXT NOT NULL, content_hash TEXT NOT NULL,
  times INTEGER NOT NULL,                      -- how often: the content may be imported again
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

-- Where a photo was taken, as found in the border file (place.rs). A cache like
-- external_seen: not in the canonical dump, empty after a rebuild. It counts
-- only while the asset has this position and this file is the one installed.
CREATE TABLE asset_place (
  asset_id   TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  lat        REAL NOT NULL,
  lon        REAL NOT NULL,
  file       TEXT NOT NULL,                    -- the border file's id
  town       INTEGER,                          -- its rows; all NULL where nothing holds the position
  region     INTEGER,
  country    INTEGER
) STRICT;

-- The same of the landmark file (place.rs). Apart, so that either file comes, changes or goes
-- without the other's being looked up again.
CREATE TABLE asset_landmark (
  asset_id   TEXT PRIMARY KEY,
  library_id TEXT NOT NULL,
  lat        REAL NOT NULL,
  lon        REAL NOT NULL,
  file       TEXT NOT NULL,                    -- the landmark file's id
  landmark   INTEGER,                          -- its rows; NULL where there is none
  sight      INTEGER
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
