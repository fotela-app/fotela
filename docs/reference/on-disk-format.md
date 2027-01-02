---
title: The on-disk format (plaintext mode)
status: current
last_reviewed: 2026-12-31
applies_to: [crates/fotela-protocol/src/, crates/fotela-store/src/plain.rs, crates/fotela-store/src/places.rs, crates/fotela/tests/fixtures/plain-v1/]
---

# The on-disk format (plaintext mode)

## 5. The on-disk format (plaintext mode) [A1]

### 5.1 The data directory

```
<data>/
  instance.json                 truth: instance_id, mode, format_version, creation time; and `"originals_elsewhere": true`, only in an encrypted directory whose originals are in a storage, see [the encrypted mode](../architecture/encrypted-mode.md#originals-in-a-storage)
  config.toml                   settings the user may change: a head comment and `[serve]` (`listen`, `origins`, `trust_proxy`), where `serve` listens when started with no listening flag; written whole by `fotela listen set` and the page (`fotela-core/src/config.rs`); and `[search_helper]` (`address`, `fingerprint`, `token_file`), a search helper shared by several households, written only by whoever runs the server, see [search](../architecture/search.md); and `[[workers]]` (`address`, `fingerprint`, `token_file`, and `connections`, 1 when absent), the photo workers, written likewise, see [photo workers](../architecture/workers.md); and what whoever runs the server sets, never written by fotela: `[fixed]` (`settings`), see [fixed settings](../architecture/fixed-settings.md), and `[operator]` (`socket`, `look_only`), see [the operator channel](../architecture/operator-channel.md), and `[sign_in]` (`name`, `issuer`, `authorize`, `client_id`, `jwks`), see [signing in with a sign-in service](../architecture/outside-sign-in.md)
  config.toml.restored          only after `fotela backup restore`, when the original had a `[serve]`, `[search_helper]`, `[fixed]`, `[operator]`, `[sign_in]` or `[originals]` table or a `[[workers]]` entry: those tables, set aside, see §34
  watch.json                    truth: the watched folders, their libraries and delete switches, see §26
  backup.json                   truth: where backups go (if set), may hold the password; never backed up, see §34
  originals-key                 truth, only in an encrypted directory whose `[originals]` says `key_file = "originals-key"`: the storage's key, sealed; never backed up, see [the encrypted mode](../architecture/encrypted-mode.md#originals-in-a-storage)
  watch.json.restored           only after `fotela backup restore`: the original's watched folders, set aside, see §34
  LOCK                          state: process lock, exclusive for writing commands, shared for verify / status
  .fotela-lock/                 state: the lock's own files, see §29
    mode                        the lock mode, written once by the first exclusive open
    index_epoch                 the session that last opened the directory for writing (§29.3)
    lease.<epoch>               lease mode only: the record of one writer or reader (§29.9)
  .fotela-probe-*               state: the file-system probe's files off a local disk (also in meta/, originals/, .staging/), removed before the open finishes
  originals/<slug>/             truth: the originals; not created for an external library, whose files stay in its folder (§24)
    2019/06/20190612-083100-ab12cd34.heic
    2019/06/20190612-083100-ab12cd34.mov      the Live Photo's video, same name as the main picture
    undated/7f3a9c0e11d2.png
    .staging/                   state: staging area; also uploads in progress, u-<id>.upload and u-<id>.json (§30)
  meta/<slug>/
    library.json                truth: library_id, slug, display name, external library root folder
    assets/2019/06/20190612-083100-ab12cd34.heic.json   truth: one sidecar per asset
    assets/by-id/<asset_id>.json                        truth: a sidecar of an external library (§24)
    journal/seg-000000000001.jsonl                      truth: the journal
    trash/<ULID>.json           truth: one document per emptying of the trash, never read by the index, see §33
    .importing                  state: marker, an import is in progress, see §6.4
    .merging                    state: marker, a merge is in progress, names which pairs, see §23
    .returning                  state: marker, sidecars are coming back from a backup, see §6.4
  meta/system/accounts.json     truth: accounts, per-library grants, devices and groups, see §27 and §28
  meta/system/links.json        truth: invitations and reset links, see §5.5
  meta/system/family.json       truth: the family's members and the facts between them, see §5.5
  meta/audit/                   reserved for an audit log; nothing writes it yet
  db/                           cache
    index.db                    the index
    index_epoch                 the session that last brought this index up to date (§29.3)
    lease_epoch                 lease mode only (§29.9)
    sessions.json               the browser sessions `serve` keeps across a restart, hashes only; deleting it signs everyone out (§27.4)
    moving.json                 the import from another service that has begun, and how the last one ended; deleting it means that it does not go on by itself after a restart
    models/                     the search packs, one folder each (`eg2q8/`, its `installed.json` written last), installed by the `fotela-search` helper; and `settings.json`, the search settings (model, speed, a remote helper), readable by its owner only
    places/                     the border files of place names, one `<id>.db` each, downloaded when an administrator asks ([place names](../architecture/place-names.md)), and in `landmarks/` the landmark files; not backed up, and not sealed in an encrypted data directory
    face-models/                a face model an administrator downloaded, with its notice ([faces](../architecture/faces.md)); not backed up, and not sealed in an encrypted data directory
    backup-cut-*/               a temporary copy while a backup is made (§34)
  derived/<slug>/               cache: thumbnails, and the faces found on each photo (faces-<version>/)
```

**Truth** cannot be derived from anything else (plan §3.2.1); a backup copies all of it except
`backup.json`, `originals-key` and the files of an external library only when asked to (§34). **State** belongs to a running or an interrupted command and is not backed
up. **Cache** can be deleted and comes back. When `FOTELA_CACHE` is set, `db/` and `derived/`
are not in the data directory but in `<cache>/<instance_id>/` (§29). `system` and `audit` cannot
be library slugs, because `meta/system/` and `meta/audit/` are taken.

`format_version` in `instance.json` is the version of the whole on-disk format. A program that
finds a version newer than its own refuses to start and does not try to read it.

### 5.2 How originals are named

`<year>/<month>/<YYYYMMDD>-<HHMMSS>-<hash8>.<ext>`

**The same file must get the same path, whenever it is imported and wherever it comes from.** So
the rule depends only on the file's content:

1. **The time is the local wall-clock time recorded in the file**, with no time zone conversion:
   - Photos: EXIF `DateTimeOriginal`; if it is absent, `DateTimeDigitized`.
   - Videos: if Apple's `com.apple.quicktime.creationdate` (which carries a time zone) is
     present, its local time; otherwise the creation time in the container, which is UTC, used as
     it is, with the offset recorded as 0. A container time of zero (the year 1904) counts as
     absent.
2. **A file whose time cannot be read goes into `undated/`**, named `<hash12>.<ext>`. Neither the
   import time nor the file system's modification time is used: both change when the file is
   copied in another way, and that would break the property above.
3. `hash8` is the first 8 hex digits of `content_hash`. When two files of the same second also
   share the first 8 digits but differ in content, the hash part is lengthened in turn to 12, 16,
   24, 32, 64 digits.
4. `ext` is decided by type sniffing (the file's content), in its lowercase canonical form. The
   source file's extension is neither looked at nor copied. The types imported: `jpg`, `png`,
   `gif`, `webp`, `heic`, `heif`, `avif`, `dng`, `mov`, `mp4`, `m4v`, `3gp`, `mkv`, `webm`, `avi`.
   **TIFF, and RAW formats other than DNG, are skipped**, and the import report lists each
   one: most of them share TIFF's file header, so they cannot be told apart and would get a wrong
   extension, and a path once fixed cannot change. A file that is not recognised is skipped and
   listed in the same way.
5. **Assets with more than one blob**: only a non-primary blob that is paired in the same import
   borrows the primary's file name stem, with its own extension. This is the only exception to
   the property above: its path depends on its partner. A file imported on its own is always
   named by its own content. When a pair is found only later, the files do not move, and the
   merge rule in §5.3 applies.
6. **A path, once fixed, never changes**. When a user corrects the capture time later, only the
   journal and the database change; the file does not move.

The timestamp used for sorting has nothing to do with naming; see §7.2.

### 5.3 The sidecar

One JSON file per asset. To save space, the example below puts some keys on one line; a real
file has one key per line.

**Rules for stable bytes** (the same content must produce the same bytes; backups and "importing
three times changes nothing" both depend on it):

- UTF-8, an indent of two spaces, one newline at the end of the file.
- Keys are written in the order of the example below. A top-level key this version does not know
  is kept as it is, after the known keys.
- A value that is absent is **left out**; `null` is not written. On reading, `null` and a key
  that is left out mean the same.
- Latitude and longitude are stored to 7 decimal places and altitude to 0.1 m, rounded by the
  extractor before it writes; numbers are written in the shortest form that reads back to the
  same value.
- `exif.content_identifier` (from extractor 3) is the content identifier that Apple writes into
  both the picture and the video of a Live Photo. It is recorded exactly as the file has it; when
  the file has none, the key is not written. It comes last in `exif`, so older sidecars keep their
  bytes (§23).
- `exif.rotation` (from extractor 4) is how far a video's frames are turned clockwise to show them
  upright: 90, 180 or 270, read from the display matrix of its first video track (`tkhd`). It is
  left out for a picture, for a video whose matrix is the identity, and for one that mirrors,
  scales or turns by anything other than a quarter. It comes after `content_identifier`, last in
  `exif`, so every sidecar written before keeps its bytes. `width` / `height` of a video stay the
  stored size; the size it is shown at is turned by this value.
- The lens and exposure of a picture (from extractor 5) follow `rotation`, last in `exif`, in this
  order, each only when the file's EXIF has it: `lens_model` (LensModel, a string),
  `focal_length_mm` (FocalLength, the physical focal length, not the 35 mm equivalent),
  `focal_length_35mm` (FocalLengthIn35mmFilm, the 35 mm equivalent as the file states it, an
  integer: 26 for an iPhone's 4.25 mm), `f_number` (FNumber), `exposure_time` (ExposureTime,
  seconds as the file's fraction in lowest terms: `"1/500"`, `"2"` for whole seconds, `"13/10"`),
  `iso` (PhotographicSensitivity, an integer) and `exposure_bias_ev` (ExposureBiasValue).
  `focal_length_mm`, `f_number` and `exposure_bias_ev` are rounded to 2 decimals (an iPhone's
  f/1.78 and 6.86 mm stay as written; −1/3 EV is `-0.33`), and `-0.0` is written `0.0`. Zero
  means unknown, so the key is left out, for all but the bias: `0.0` EV is a fact. Videos have
  none of them. A sidecar written before keeps its bytes.
- `width` / `height` are the stored pixel size (not turned for orientation). From extractor 2,
  for JPEG, PNG, GIF and WebP they are read from the file header (without decoding pixels), and
  when they differ from EXIF the header wins. HEIC, AVIF, DNG (the whole sensor) and video still
  take what the metadata records, and the keys are left out when there is nothing (§21).

```json
{
  "v": 1,
  "asset_id": "01JDXK3M8Q4T7W2N5R9B6C0FHZ",
  "imported_at": "2026-11-25T08:12:44Z",
  "extractor": 1,
  "blobs": [
    { "role": "primary", "content_hash": "ab12cd34…", "size": 2481923,
      "mime": "image/heic", "locator": "p:2019/06/20190612-083100-ab12cd34.heic",
      "original_name": "IMG_1234.HEIC" },
    { "role": "live_video", "content_hash": "55e0aa91…", "size": 3120044,
      "mime": "video/quicktime", "locator": "p:2019/06/20190612-083100-ab12cd34.mov",
      "original_name": "IMG_1234.MOV" }
  ],
  "exif": {
    "captured_local": "2019-06-12T08:31:00",
    "captured_offset_min": 480,
    "width": 4032, "height": 3024, "orientation": 6,
    "gps": { "lat": 22.2783, "lon": 114.1747, "alt": 12.0 },
    "camera_make": "Apple", "camera_model": "iPhone 8"
  },
  "sources": [
    { "kind": "dir", "at": "2026-11-25T08:12:44Z" }
  ]
}
```

**What the sidecar holds and what the journal holds** (each field belongs to exactly one of them)

| The sidecar | The journal |
|---|---|
| Whether the asset exists, `asset_id` | Adding and removing tags |
| The blob list, hashes, sizes, locators, original file names | Favourites, ratings |
| Facts extracted from the file (the `exif` section) | Albums and their members |
| Records of where the import came from | The user's changes to title, description, capture time, location |
| | Trash, purge, hiding |
| | People and what a person decided about faces: who a face is, who it is not, which faces to leave unnamed, and the library's face switch and face model (`face-clustering`) |

Rules:

- **Only the importer writes sidecars**. A user operation never changes a sidecar. New sidecars
  come from `import` (which watched folders, §26, and uploads, §30, also go through), `scan` (an
  external library, §24) and `repair --adopt-orphans`; an import never replaces a sidecar that is already there. An existing
  sidecar is rewritten in three cases only, each an action of the importer: `fotela reextract`
  extracts again after the extractor version went up, and changes only the `exif` section and
  sets `extractor` to the current version (§21); a merge adds a blob to an asset (a Live Photo's
  video that was imported on its own), see below; and `scan` records that a file of an external
  library moved, changing only that blob's `locator` and `original_name` (§24).
- **Merging two assets afterwards** (a video was imported on its own first, and only later
  recognised as the other half of a Live Photo): this is an action of the importer, not a user
  operation. The importer adds the absorbed asset's blob to the kept asset's sidecar, and then
  rewrites the absorbed asset's sidecar as a stub:

  ```json
  { "v": 1, "asset_id": "<absorbed>", "merged_into": "<kept>" }
  ```

  The stub stays at its old key, and the file does not move. On a rebuild the stub produces an
  alias, and every journal reference to the absorbed asset resolves to the kept one. The
  `merged_into` field was reserved in P0 and is handled in the rebuild. A merge (`fotela merge`,
  `fotela repair --pair-live-photos`) joins only "one picture plus its one video", writes no
  journal record and rebuilds the index; see §23.
- **"Data a person gave", migrated from another system, goes into the journal, not into the
  sidecar.** Immich's albums, favourites and people's names are written as journal operations
  when they are migrated, with `actor` set to `migrate:immich` and the source level User
  (plan §3.13).
- **ML output goes into neither**. It lives in `derived/` and can be recomputed in bulk
  (plan §3.9).
- A field's effective value is taken by source: the user's change in the journal > the sidecar's
  `exif` > the ML result in `derived/` (plan §3.4).

### 5.4 The operation journal

One per library, stored as JSON Lines in segments.

```
meta/<slug>/journal/
  seg-000000000001.jsonl      sealed
  seg-000000004097.jsonl      current segment
```

**Segments**

- The number in the file name is the sequence number of the segment's first record.
- The first line of each segment is the segment header, which records a digest of the previous
  segment:

  ```json
  {"type":"segment","v":1,"first_seq":4097,
   "prev":{"name":"seg-000000000001.jsonl","records":4096,"last_seq":4096,"blake3":"…"}}
  ```

- A segment is sealed at 4096 records or 8 MiB, and a new segment starts. A sealed segment never
  changes again; `verify` checks it against the hash in the next segment's header.

**Records**

```json
{"v":1,"seq":4098,"ts":"2026-11-25T08:20:01Z","actor":"user:01JD…",
 "op_id":"01JDXM…","op":"tag.add","args":{"assets":["01JDXK3M…"],"tag":"beach"}}
```

| Field | Meaning |
|---|---|
| `seq` | Increases monotonically within the library, starts at 1, is assigned by the server, and has no gaps |
| `actor` | Who made it: `user:<account_id>`, `link:<link_id>` (a guest of a collect link: the link's ULID), `web`, `user:local`, `cli`, `scan`, `takeout`, `time-zone`, `trash`, `recovery`; a migration will add its own (`migrate:immich`). Free text |
| `op_id` | An idempotency id (a ULID) made by the client. An `op_id` is appended at most once |
| `op` / `args` | See the table below |

**Operations** (from P0, apart from the three album-sharing operations added in `share-albums`, the three added in `family-and-friends` (`album.grant_group`, `album.revoke_group`, `album.leave`, 2026-12), the four collect operations added in `family-and-friends` (`album.collect`, `album.collect_remove`, `asset.guest`, `asset.release`, 2026-12), the ten people and faces operations added in `face-clustering`, both 2026-12, and `asset.distinct`, added in `similar-photos` on 2026-12-31)

| op | args | Meaning |
|---|---|---|
| `tag.add` / `tag.remove` | `assets[]`, `tag` | Add to and remove from a set. For one (asset, tag) pair, the higher sequence number wins |
| `favorite.set` | `assets[]`, `value` | The later one wins |
| `album.create` | `album_id`, `title` | |
| `album.rename` / `album.delete` | `album_id`, … | |
| `album.add` / `album.remove` | `album_id`, `assets[]` | Add to and remove from a set |
| `album.share` | `album_id`, `shared` | Switch showing the album to the accounts named on it on or off. The list is kept either way (added in `share-albums`) |
| `album.grant` | `album_id`, `account_id`, `level` | Name an account the album is shown to while sharing is on. `level` is `reader`, the only level so far; a record with another level is skipped on replay (added in `share-albums`) |
| `album.revoke` | `album_id`, `account_id` | Take an account off the album (added in `share-albums`) |
| `album.grant_group` | `album_id`, `group_id`, `level` | Name a group of the account document (§5.5) the album is shown to, while sharing is on, to each of its members. `level` is `reader`; a record with another level, or a `group_id` that is not a group id, is skipped on replay. Who is in the group is read when a request is answered, not when the record is written (added in `family-and-friends`) |
| `album.revoke_group` | `album_id`, `group_id` | Take a group off the album (added in `family-and-friends`) |
| `album.leave` | `album_id`, `account_id` | The account stops being shown the album, whatever grant shows it, until an `album.grant` names it again. The server sends it only for the account that asks, through the album's own leave route; the write route refuses it (added in `family-and-friends`) |
| `album.collect` | `album_id`, `link_id`, `ends`, `on`, `review`, `guests_see` | Makes the album's collect link `link_id` (a ULID) or, for one already made, states its whole state again: `ends` is a time or `null` (never), `on` whether it works, `review` whether a guest's files wait for a writer, `guests_see` whether guests see the album. The link's token is never in the record (`links.json`, §5.5) (added in `family-and-friends`, as the three below) |
| `album.collect_remove` | `album_id`, `link_id` | Removes the link for good: its id never works again |
| `asset.guest` | `asset_id`, `album_id`, `link_id`, `guest_id`, `name`, `waiting` | The asset came through the collect link from the guest `guest_id` (32 lower-case hexadecimal characters: the first half of the BLAKE3 hash of the guest's secret), who gave `name` (1 to 64 characters, none a control character; the actor is `link:<link_id>`). While `waiting` is true every read leaves the asset out but the album's waiting list |
| `asset.release` | `asset_id` | A writer lets a waiting asset in |
| `field.set` / `field.clear` | `asset`, `name`, `value` | The user overrides a field; `clear` falls back to the EXIF value. The fields are in the table below |
| `asset.trash` / `asset.restore` | `assets[]` | Into and out of the trash |
| `asset.purge` | `asset`, `content_hashes[]` | Permanent deletion, see §6.5 |
| `person.create` | `person_id`, `name` | Name a new person of the library (added in `face-clustering`, as the nine below) |
| `person.rename` | `person_id`, `name` | |
| `person.merge` | `person_id`, `into` | Move every decision about `person_id` to `into`. From then on `person_id` stands for `into` |
| `person.delete` | `person_id` | Forget the person and every decision about them |
| `person.link` | `person_id`, `member_id` | This person is that member of the family (`family.json`, §5.5). A person has one member at most; a later `person.link` replaces it, and `person.merge` keeps the survivor's and takes the merged person's when the survivor has none. A `member_id` that is no ULID is skipped on replay; whether the member is in `family.json` is not checked on replay, because it may have been removed since (the server checks when it is sent) (added in `family-and-friends`) |
| `person.unlink` | `person_id` | This person is no member of the family (added in `family-and-friends`) |
| `face.assign` | `person_id`, `faces[]` | These faces are this person. A face is one person's at most, so this takes the face from anyone else |
| `face.reject` | `person_id`, `faces[]` | These faces are not this person. Replaces an assignment of the face to this person |
| `face.clear` | `person_id`, `faces[]` | Take back this person's assignment or rejection of these faces |
| `face.ignore` | `faces[]`, `value` | Leave these faces unnamed: not a face, or a stranger. `value` false takes that back |
| `faces.enable` | `value` | The library's face switch. The later one wins |
| `faces.model` | `model` | The library's face model: `sface` (the default) or `edgeface`. The later one wins |
| `face.skip` | `faces[]`, `value` | These faces were asked about and left to be asked again later. `value` false takes that back; a later `face.assign`, `face.reject` or `face.ignore` with `value` true of a face ends its skip, and `face.clear` or `face.ignore` false does not bring it back. Leaves every decision about the face as it is (added in `face-clustering` on 2026-12-07, after the ten above, with the user's approval) |
| `asset.distinct` | `distinct_id`, `assets[]`, `value` | `value` true: these photos (2 to 1000 different ids) were seen together and are all to stay, so they are not asked about as similar again. `distinct_id` is a ULID given by whoever records it. `value` false, without `assets`: takes back the decision of that id and no other (added in `similar-photos` on 2026-12-31, with the user's approval) |

The fields `field.set` can change, and the shape of each value:

| `name` | `value` |
|---|---|
| `title`, `description` | A string |
| `captured` | `{"local": "YYYY-MM-DDTHH:MM:SS", "offset_min": integer}`; `offset_min` may be left out |
| `gps` | `{"lat": number, "lon": number}` |
| `rating` | An integer from 1 to 5: `4`, never `4.0` or `"4"`. There is no EXIF layer, so `field.clear` leaves the asset unrated (added in `web-icloud-look`, 2026-12-10, with the user's approval) |

Other details:

- The comparison key of a tag is the tag with leading and trailing white space removed, in
  lowercase. The display name is the spelling of its first appearance, and it does not change
  after that.
- `album.create` with an `album_id` that already exists has no effect (the album created first
  wins). `album_id` is limited to `[A-Za-z0-9_-]{1,64}`.
- `album.delete` also removes the album's sharing: an album created later with the same id is
  shown to no one until it is shared again. A build older than `share-albums` skips the three
  sharing operations, so it shows no album to an account outside the library.
- A build older than `web-icloud-look` does not know the field `rating`: replaying the journal
  it counts each `field.set` of it as invalid and skips it, its `field.clear` changes nothing,
  every other record applies as before, and `verify` finds nothing wrong (run on 2026-12-10
  with the binary of `main` at 83dfe98). It does so on an index of its own: `SCHEMA_VERSION`
  went from 12 to 13 with the field, so each build rebuilds an index the other made rather than
  keep one that holds, or lacks, the ratings.
- `album.grant_group` and `album.revoke_group` behave as `album.grant` and `album.revoke` do, for a group: `album.grant_group` of a group already named, and `album.revoke_group` of one that is not, change nothing. A live submission through the write route is refused unless a group has that id, while replay keeps any well-formed one, because the group may have been removed since. `album.leave` of an account that already left changes nothing; `album.grant` of that account undoes it. A build older than `family-and-friends` skips the three, so it shows an album to no one through a group and to a person who left it as it did before they left. The grants of a group on a *library* are not operations: they are in the account document (§5.5), and a grant there may carry `since`.
- The four collect operations (added in `family-and-friends`; each has a golden test, byte for byte) are written with their `args` keys sorted. `album.collect` of a link id that was removed, that is another album's or whose album does not exist, and `album.collect_remove` of one that is not live, are skipped on replay; a new link on an album removes the one it had. A live submission through the write route is refused for all four, which have routes of their own. `asset.guest` and `asset.release` of an asset that is gone are skipped. `asset.restore` does not clear `waiting`: a file left out and restored waits again. A build older than `family-and-friends` does not know the four and skips them on replay.
- `asset.distinct` (a golden test, byte for byte, for each of its two forms) is written with its `args` keys sorted. A decision is known by its id and not by its photos, because a purged photo is missing from the start of a replay: had {A, B, C} been kept, {A, B} been taken back and C purged, a decision known by its photos would be {A, B} on a live index and nothing on a rebuilt one. An old id of a merged asset stands for the one it was merged into, a purged photo leaves its decisions, and a decision of fewer than two photos is gone. A later record with the same id replaces the decision. A live submission is refused when the id is in use, or when `value` is false and no decision has it; on replay the second changes nothing. A build older than `similar-photos` does not know the operation and skips it on replay: `verify` says so as a warning and every other record applies as before (run on 2026-12-31 with the binary of 0.2.0).
- The state of an upload of a guest (`originals/<slug>/.staging/u-<id>.json`, not truth) has one key more, `guest`: `{"link_id", "guest_id", "name"}`, the link, the guest and the name they gave, never the token. An account's upload has no such key, and its state is as it always was; a state whose `guest` is not an object of three strings is refused.
- `album.grant` of an account already named, and `album.revoke` of one that is not, change
  nothing. A grant names an account by its id; a live submission is refused unless an enabled
  account has that id, while replay keeps a grant whatever became of the account (a disabled
  account cannot log in, so it sees nothing).
- A face is `{"asset": <asset id>, "box": [x, y, w, h]}`: its asset and where it is in it,
  never a model's identifier, so that a decision can outlive the model that found the face. The
  box is four integers in units of 1/10000 of the asset's width and height as displayed (after
  orientation), from the top left corner. `w` and `h` are at least 1, and `x + w` and `y + h`
  are at most 10000. An operation names 1 to 1000 faces. A `person_id` is limited to
  `[A-Za-z0-9_-]{1,64}`, like an `album_id`. A name is 1 to 200 characters once leading and
  trailing white space is removed. The record keeps the name as written, and the index shows it
  without that white space. A `model` is 1 to 32 characters of `[a-z0-9-]`. The record and the
  index keep any such value as written, a model this build does not know included, since a
  later build may know more models; what a value means is decided where it is used. A record of
  these ten operations that breaks one of these rules is skipped on replay, and `verify` reports
  it as a warning.
- `person.create` with a `person_id` that exists has no effect (the person created first wins).
  Neither has one with the old id of a merged person: that id stands for the person it was
  merged into. `person.delete` frees the ids merged into the person, and a person created later
  with one of them starts with no decisions.
- A record that names a person by the old id of a merged person applies to the person it was
  merged into, after any number of merges. Merging a person into themselves changes nothing.
  When a merge meets a face that one of the two assigned and the other rejected, the assignment
  is kept.
- Ignoring a face does not remove the decisions about it. A purged asset's faces go with it.
- A build older than `face-clustering` skips the ten people and faces operations.
- The time an asset entered the trash, which `asset.trash` records, is the record's `ts`. A
  `trash` of an asset that is already in the trash does not change that time.
- A live submission is checked first: if it refers to an asset, album or person that does not
  exist, or a value has the wrong shape, it is refused and nothing is written to the journal. A
  `person.create` of an id taken in any library, and a `person.merge` of a person into themselves,
  are refused too. Replay is
  lenient: see below.

Operations added later are only added; existing ones never change. On an `op` it does not know,
`rebuild` skips it and counts it, and `verify` reports a warning, not an error. This way an older
program can read a journal written by a newer one.

**A torn tail in the current segment**: at start, if the last line of the current segment has no
newline or cannot be parsed, the file is truncated to the last complete record. This is safe: a
confirmation is sent only after fsync (§6.5), so the torn record was never confirmed. Only the
last line of the current segment is treated this way. A bad line anywhere else is always damage,
and `verify` reports it as an error.

**How long an `op_id` is kept**: only the last 100,000 records are deduplicated (counted by
`seq`, not by time). A rebuild refills this table from the end of the journal, so the table is
also a deterministic function of the journal.

**A reference to an asset that does not exist** (it was purged, or its sidecar is lost): replay
skips that asset in that record, counts it and reports the count, and does not stop. A record
that names an album or a person that does not exist is skipped whole and counted the same way.

**Checkpoints (not built; measured, and then decided against)**

v0.1 planned to write the folded state as a checkpoint each time a segment is sealed, so that a
rebuild could replay from the newest checkpoint onward. This was not done: a rebuild always
replays from the first record. It was measured on 2026-11-27 (the numbers are in §8.2): a rebuild
of 100,000 assets plus 100,000 records took 17.3 seconds, and with 1,000,000 records 28.1 seconds;
replaying one record took about 12 microseconds. All of these are within the one minute of §8.2,
and on that basis the user decided not to build checkpoints. A checkpoint needs a second code
path, "load rows from a state", and that weakens the property "live and rebuild take the same
path"; it is not worth it unless numbers force it. Consider it again when a rebuild takes more
than a minute. Even then it can only be a cache (in `db/` or `derived/`, checked against the
hashes of the segment chain, and deleting it only makes things slower), not truth, and every
segment file is still kept.

### 5.5 The account document, `links.json` and `family.json`

All three are in `meta/system/`, rewritten whole on every change, never in the index, and have the byte rules of the sidecar: UTF-8, two-space pretty printing, keys in the order of the struct, one newline at the end, unknown keys kept and written after the known ones (sorted). The three refuse a document whose `v` is not 1 and are never taken as empty when they cannot be read. Golden tests pin them (`fotela-protocol/src/accounts.rs`, `links.rs`, `family.rs`). They only grow: what [accounts](../architecture/accounts.md) describes is how they are used.

**`accounts.json`** (`{"v", "accounts", "devices"?, "groups"?}`). Each key added by `family-and-friends` is written after the keys that were there, and left out while empty, absent or false, so that a document that uses none is byte for byte what an older build wrote, and an older build keeps the keys it does not know when it writes the document back:

- An account's new keys come after `grants`, in alphabetical order: `ends` (a time in UTC: from then the account is as disabled), `invitation` (the id of the link it was made with), `left` (ids of libraries the account left while a group still grants them), `outside_id` (the id at the [sign-in service](../architecture/outside-sign-in.md) by which the person is signed in, 1 to 255 visible ASCII characters; it counts only while the password is the word `outside`), `removed` (true: only `account_id`, `name` and `created` still mean anything; `disabled` is true with it, the password is the text `removed` and the login is `gone-` and the id in lower case) and `seen_shared` (when the account last looked at what is shared with it).
- An account's `password` is the PHC string of its Argon2id hash, or a word that is no hash, so that every build refuses every password: `removed`, `unset` for the first administrator until their first password is set, or `outside` for an account a sign-in service signs in. A build that does not know `outside` lets nobody log in to it, and an administrator can set a password there; from then on the password counts and the `outside_id` that stays beside it does not.
- A grant `{library_id, level}` may carry `since`, the time it was first given.
- A device is `{device_id, account_id, name, token, created, by?}`, `token` being the BLAKE3 hash of its token ([listening and devices](../architecture/listening-and-devices.md) §28.2). `by` (`add-a-phone`) says how the device was added when not with the password. The one value written is `code`, for a phone that logged in with a one-time code; the key is left out for a device that logged in with the password, so a document without such a phone is byte for byte what it was. Any value of `by`, one a later build writes included, is kept, and means that the device needs the account's current password to set a new one.
- `groups` comes after `devices`: `[{"group_id", "name", "members": [account_id…], "grants": [grant…]}]`. A group's grants are its own; no account's `grants` holds what a group gives.

**`links.json`** (`{"v", "links"}`). A link is `{link_id, kind, created, by?, ends?, used?, withdrawn?, token?, hash?, account_id?, name?, role?, groups?, grants?, own_library?, library_id?, relation?, account_ends?, album_id?}` in this order, each key left out while absent, empty or false. `kind` is free text: `invitation`, `reset`, `collect`, or one a later build adds, which is kept and not refused. Ids are ULIDs, times are UTC.

- An invitation's `token` is `fi1_` and 64 lower-case hexadecimal characters (32 random bytes). It is stored while the invitation is live, so that it can be shown again (`serve` does not show that of an invitation for an administrator a second time, [accounts](../architecture/accounts.md) 27.9), and erased when the invitation is used, has ended or is taken back, and by the hourly tidy; an erased token is never written back. A collect link's token is kept the same way (`fc1_`), with the link's `album_id` (a string, the album the link is on, written as the journal writes an album id, after the other known keys so that a build that does not know the key keeps it among the unknown ones with the same bytes); it is erased when the link is removed, which sets `withdrawn`, and the link's own state (when it ends, whether it is on) is the journal's, not this document's ([collecting by link](../architecture/collect-links.md)).
- A reset link has no token in the document, only `hash`, `blake3:` and 64 lower-case hexadecimal characters of the BLAKE3 hash of its token (`fr1_` and 64 hex), as a device's token is kept. Nothing in the document, a log, an error or the journal ever holds a reset token.
- `ends` is when the link stops working; `used` and `withdrawn` are when it was used and when an administrator took it back. A link that was used, taken back or ended stays 30 days and is then dropped. An account that carries an invitation's id in `invitation` makes the invitation count as used, whatever the document says.
- `library_id` is the library made for an invitation with `own_library`, written before the account, so that a crash in joining finds it again.
- `relation` is `{kind, of}` on an invitation: the person who joins is `kind` of the member `of` (`parent`: the person joining is that member's parent). `kind` is one of the five of `family.json`; `of` is a member id. Joining writes the member and the fact from it ([family](../architecture/family.md)). Keys it does not know are kept.

**`family.json`** (`{"v", "members", "relations"}`, never taken as empty when it cannot be read, as the other two). Added by `family-and-friends`; a data directory without it has no members and no facts. `members` is a list of `{member_id, name, account_id?, gender?, memorial?, rename?, picture?}` in this order, each key after `name` left out while absent or false, and in the order members were made. `member_id` is a ULID. `account_id` is the account the member is. `gender` is `female` or `male`. `memorial` is true for a member no longer living. `rename` is `self`: only the member's own account and an administrator rename the people in photos linked to the member. `picture` is `{library_id, asset_id, box}`, a face named as `face.assign` names one (`box` is `[x, y, w, h]` in 1/10000 of the picture). `relations` is a list of `{kind, a, b}`: `a` is `kind` to `b`. `kind` is free text, so that a kind a later build adds is kept: `parent` (`a` is `b`'s parent), and the symmetric `partner`, `sibling`, `friend` and `relative`, stored with the smaller member id as `a`. What one member is to another is worked out from the facts and not stored. Keys unknown to the build are kept at each level and written after the known ones, sorted. A `v` newer than 1 is refused.

---
