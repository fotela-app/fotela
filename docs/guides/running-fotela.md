---
title: Running fotela
status: current
last_reviewed: 2026-12-30
applies_to: [crates/fotela/src/main.rs, scripts/build-heif-bundle.sh, scripts/build-video-bundle.sh, scripts/fetch-restic.sh, scripts/fetch-face-models.sh, scripts/convert-edgeface.sh, scripts/build-places.sh, scripts/build-landmarks.sh, scripts/probe-nfs-target.sh, scripts/test-nfs.sh, crates/fotela/src/backup_cli.rs, crates/fotela/src/faces_cli.rs, crates/fotela/src/search_cli.rs, crates/fotela/src/migrate_cli.rs, scripts/build-search-pack.sh]
---

# Running fotela

Every command a person runs, the environment variables that say where the data directory and
its cache live, and how to build the helpers that ship beside the executable. Every command
takes `--json`. Exit codes: 0 fine, 1 a problem found in the data, 2 usage or environment.

Run the program:

```sh
export FOTELA_DATA=~/some-data-dir
target/release/fotela init "$FOTELA_DATA" && target/release/fotela library create family
target/release/fotela import <path> --library family
target/release/fotela library create trips --external ~/Pictures/Trips   # an external library: the folder is indexed in place, never written to (while `serve` runs, an administrator's POST /api/admin/libraries does it)
target/release/fotela scan --library trips [--full] [--accept-empty]     # index it; again after the folder changed (while `serve` runs, POST /api/admin/libraries/trips/scan {"full", "accept_empty"?})
target/release/fotela watch add ~/PhoneSync --library family [--delete-after-import]   # a watched folder; also `watch list`, `watch remove <dir>`; only while no server runs (while `serve` runs, an administrator's POST /api/admin/watch does it)
target/release/fotela watch run [--once]   # import what appears there, without the web server (`serve` does the same while it runs)
target/release/fotela verify --full   # while `serve` runs, an administrator's POST /api/admin/verify {"full": true} does it; also `rebuild`, `repair [--adopt-orphans]`, `status`; `debug routes` prints every route and what it needs
target/release/fotela backup set <dir> [--external] [--password-stdin]   # where backups go (an existing folder, empty or already holding this data directory's backup); also `backup unset|push [--accept-gone]|status`; only while no server runs (the page has a button)
target/release/fotela backup list|verify [--full]|prune [--apply] --from <dir>   # the backup folder alone, also while a server runs; `backup restore --from <dir> <new-data-dir> [--at ID] [--external-to DIR] [--originals disk|storage] [--full]` (while `serve` runs, Administration › Backup › Restore… does it too, and puts back single missing files)
target/release/fotela serve [--no-login] # where `listen set` saved, else http://127.0.0.1:8470; the only process using the data directory while it runs; --no-login lets anyone on this computer in as the administrator for that run
target/release/fotela serve --listen 0.0.0.0:8470 --origin http://nas.local:8470   # for this run, whatever is saved (`--port N` for this computer only): reachable from other devices it needs an account and every name it is reached by; behind a reverse proxy: --listen 127.0.0.1:8470 --origin https://photos.example --trust-proxy 127.0.0.1
target/release/fotela serve --share-listen 0.0.0.0:8471 --share-origin https://share.example   # a second address for people with a collect link and no account: the guest routes are served there and nothing else, and not at the main address; needs an account, a port of its own and, unless it is this computer's own, --share-origin; for this run (saved from the page: `share_listen` and `share_origins` in the `[serve]` table of config.toml, used at start when no flag is given)
target/release/fotela listen set --listen 0.0.0.0:8470 --origin http://nas.local:8470   # save it in config.toml, for every start without a listening flag (`--port N`, or the flags above); `listen show` says what is saved; only while no server runs (while `serve` runs, an administrator does it from the page, which keeps the change from the new address or sees it go back after two minutes)
target/release/fotela device list [--login anna]   # the devices (phone apps) logged in to accounts; also `device revoke <device_id>`; only while no server runs
echo 'the password' | target/release/fotela account create anna --admin [--name Anna]   # an account (the first must be an administrator); also `account list`, and `account password <login>` (a new password, the same way; how a locked-out administrator gets back in), and `account tie <login> <id>` (a sign-in service signs the person in: docs/architecture/outside-sign-in.md); only while no server runs
target/release/fotela takeout <takeout-dir> --library family [--apply]   # fill missing metadata from Takeout sidecars
target/release/fotela migrate --from takeout <takeout-dir> --library family [--apply]   # move in from another photo service: its photos and albums, and what it knows of them; a check unless --apply; only while no server runs
target/release/fotela time-zone America/New_York --library family [--from D --to D] [--apply]
target/release/fotela reextract --library family [--apply]   # rewrite sidecars written by an older metadata extractor
target/release/fotela trash add <asset-id>... --library family   # also `trash list`, `trash empty [--older-than 30d] [--apply]`; `fotela restore <asset-id>... --library family` takes assets out of the trash; `serve --empty-trash` empties daily what is 30 days old (never without the flag), and an administrator can have it emptied on the page (POST /api/admin/trash/empty); neither while a backup folder is set up and its newest backup is not complete
target/release/fotela merge <picture-id> <video-id> --library family [--apply]   # one asset out of a picture and its video
target/release/fotela repair --pair-live-photos [--apply]    # merge Live Photo halves imported apart, by Apple's content identifier
target/release/fotela faces status --library family   # whether faces are on, the model, and how many photos have been looked at; also `faces detect` (look at the rest now, as `serve` does in the background) and `faces clear` (remove what was found, under every model; names and answers stay); only while no server runs. An administrator turns faces on and chooses the model on the page (POST /api/admin/libraries/family/faces)
target/release/fotela search status   # the model packs the search helper knows, which is installed, and how many photos of each library have their vector; also `search install <file>...` (the pack's files, checked against their SHA-256), `search index --library family` (give the rest their vector now, under the model chosen when it is installed, else the one `serve` answers with), `search query --library family "a dog on a beach"` and `search clear --library family`; only while no server runs
```

`backup restore --originals` says where the originals of an encrypted backup go. At a terminal the
command asks. Without one, it is needed for a backup that has the originals beside restic's files.
`--originals storage` takes `--take-over` and `--key-file`. For another storage than the backup
names, it takes `--endpoint` with `--bucket` and `--key-file` (and `--folder`, `--region`). See
[backup](../architecture/backup.md) §34.8, and
[keeping the originals in a storage](originals-in-a-storage.md) for how to set one up. `fotela originals
check|status|take-over` are for that.

Which way in is for what:

| You have | Use |
| --- | --- |
| A folder that keeps getting photos | `fotela watch` ([watched folders](../architecture/watched-folders.md)) |
| A folder that should stay where it is | An external library: `fotela library create --external`, then `fotela scan` ([external libraries](../architecture/external-libraries.md)) |
| A folder of photos to copy in once | `fotela import` |
| An export from another photo service, with its albums and details | `fotela migrate` ([importing](../architecture/import-sources.md)) |

`fotela migrate --from` takes `takeout` (an unpacked Google Takeout of Google Photos), the one
service there is. It never writes in the export. Without `--apply` it only says what would come.

**A library is not encrypted unless you ask for it**, and at home you do not need it: the photos are
plain files on your own computer. An encrypted data directory is for a rented server or another
computer whose owner must not be able to read the photos. Against a stolen disk at home, use the
disk encryption of the system.

```sh
fotela init --encrypted <dir>                # asks for a passphrase of 16 characters or more, which you choose; shows the recovery code once
fotela serve                                 # asks for the passphrase before it opens anything or listens
printf '%s\n' "$PASSPHRASE" | fotela serve   # a program hands it in: the first line of standard input, for every command
fotela passphrase change                     # the current one, then the new one; nothing else may be using the directory
fotela passphrase reset --recovery-code      # the recovery code, then the new one
```

- **The format is a draft that no cryptographer has reviewed.** Keep no photo only there; a later
  fotela may refuse to open it. Each start says so.
- Without the passphrase and the recovery code the photos are lost. Nobody can open them, fotela's
  makers included.
- After a restart of the computer nothing is served until someone hands the passphrase in.
- **On Linux, give it room in memory.** HEIC photos and parts of videos are decoded in `/dev/shm`,
  so that nothing readable reaches the disk. A video of high quality can need 60 MB there for a
  moment, and several are decoded at once; one that does not fit gets no thumbnail. Name another
  folder kept in memory with `FOTELA_MEMORY_DIR`; fotela does not open the library when the folder
  is on a disk. In a container the room is 64 MB unless you ask for more
  ([installing](installing.md)).
- Turn swap off, or encrypt it: photos and keys in memory can be written there. `serve` warns when
  there is swap.
- **On macOS use it for trying things out only**: photos and videos are on the disk in the clear for
  the moment they are decoded.
- Back it up like any other: `fotela backup set <dir>`, or on the page. The backup is encrypted too,
  with or without a password of its own. To restore one you need the passphrase it had **on the day
  of the backup**, or the recovery code (`backup restore --recovery-code`). A copy made on the page
  opens with the passphrase of today. After a change of passphrase the older backups still open with
  the old one: if somebody learnt it, start a new backup folder and delete the old.
- For a program that restores with both, `backup restore --password-stdin` reads the backup's
  password from the first line and the passphrase from the second. All other commands read the
  passphrase first.
- **Photos in a watched folder are not encrypted** until they are imported and removed from it, which
  fotela does only with `--delete-after-import`. A removed file can often still be recovered from
  the disk, above all from an SSD. Photos sent with the app or the page leave no readable copy.
- **Photos in an external library are not encrypted** either: they stay in their folder as they are,
  and only what fotela records about them is. They go into a backup only when it has a password.
- An existing library cannot be turned into an encrypted one. It works on Linux and macOS, not on
  Windows.
- What it does not hide from whoever runs the computer is in
  [the format](../reference/encrypted-format.md).

Where the data directory lives (design §29; read by every command):

```sh
export FOTELA_CACHE=/var/lib/fotela-cache   # db/ and derived/ go under <cache>/<instance_id>/; required when the data directory is not on a local disk
export FOTELA_LOCK=auto                     # the default: flock on a local disk; lease on NFS/SMB (design §29.9; mount hard,actimeo=1); FUSE refused. FOTELA_LOCK=flock forces flock, with a warning off a local disk
export FOTELA_FS_CHECKS=warn                # or strict: an unsupported directory fsync found by the probe is then fatal
scripts/probe-nfs-target.sh <dir-on-the-mount> a|b   # phase 0: run at the same time on two Linux clients of one NFS export
scripts/test-nfs.sh [test-name]              # Linux, root, kernel NFS server running: exports a temp folder to localhost, mounts it twice, runs crates/fotela/tests/nfs.rs on it (FOTELA_TEST_NFS=works); without that variable those tests print NOT TESTED
```

The index and the thumbnails must be on a local disk, and `FOTELA_CACHE` is how they get there; the
originals, the sidecars and the journal always stay in the data directory. A directory on a network
share (NFS, SMB) therefore opens only with `FOTELA_CACHE` set, and even then nothing stops a second
fotela on another machine: [locking](../architecture/locking.md) has the rules and the reasons
(design §29). When one data directory has used its index in two places (with and without
`FOTELA_CACHE`, two caches, two computers), the next writing command rebuilds the index rather than
trusting an old one.

The helpers that ship beside the executable are built or fetched separately (the HEIC decoder needs cmake) and land under the git-ignored `target/`:

```sh
scripts/build-heif-bundle.sh target/release      # creates target/release/fotela-heif/
scripts/build-video-bundle.sh target/release     # creates target/release/fotela-video/ (decode-only LGPL ffmpeg, ~30 s)
scripts/fetch-restic.sh target/release           # creates target/release/fotela-backup/ (the official restic, pinned by SHA-256)
scripts/fetch-face-models.sh target/release      # creates target/release/fotela-face-models/ (YuNet, SFace and EdgeFace; pinned by SHA-256)
scripts/convert-edgeface.sh target/release       # makes EdgeFace's file from Idiap's checkpoint instead (needs uv), then runs the fetch
```

`--no-edgeface` leaves EdgeFace out, as the release archives do; an administrator can download it in Administration → Faces.

A helper is used only after it decodes a test picture correctly: `ffmpeg` 7.1, for one, returns
only a corner of an iPhone photo and is refused. Until then, or with no helper installed, the page
draws a placeholder cell and the original is still there. `heif-dec`, `heif-convert` and `ffmpeg`
are also looked for on `PATH`; restic, `fotela-raw` and `fotela-faces` never are, only in
`FOTELA_BACKUP_TOOL_DIR`, `FOTELA_RAW_DIR` or `FOTELA_FACES_DIR` and next to the executable.
"Next to the executable" is after symbolic links, so a `fotela` linked into a folder on `PATH`
finds the helpers beside the real file (macOS reports the link itself as the executable). What
each one reads is in [HEIC](../architecture/heic.md), [DNG](../architecture/dng.md),
[video](../architecture/video.md), [faces](../architecture/faces.md) and
[backup](../architecture/backup.md).

`fotela-search`, the search helper, is built by `cargo build` beside `fotela` (`FOTELA_SEARCH_DIR`
names another folder) and takes its models from the models folder (`db/models/` in the cache
folder), or runs on another computer with `fotela-search serve --listen <address> --models <dir>`,
paired by an administrator, or once for the fotelas of several households with `--shared`, named in
`config.toml` ([search](../architecture/search.md)).

`fotela-faces`, the face helper, is built by `cargo build` beside `fotela` and reads its models
from `fotela-face-models/` beside itself; `FOTELA_FACES_DIR` names one folder holding both. A model
is used only after it finds the faces in four known photographs and tells their people apart;
`serve` checks it in the background after it starts, and finds faces only in the libraries an
administrator turned them on for. The tests that run it:

```sh
FOTELA_FACES_DIR=$PWD/target/release FOTELA_TEST_FACES=included=works cargo test --workspace   # or -p fotela-media faces, -p fotela-core --test integration face_detection::, -p fotela --test integration faces::
```

`fotela-search`, the search helper, is built by `cargo build` beside `fotela`;
`FOTELA_SEARCH_DIR` names another folder for it. Its model packs (EmbeddingGemma 2 with 8-bit weights, `eg2q8`, 0.9 GB, the default; and `eg2`, which it took the
place of, 1.8 GB) are made by `scripts/build-search-pack.sh <dir>` (a maintainer's step: it downloads the model at pinned
revisions, exports it with pinned Python packages, and checks every file against
`scripts/search-pack/pins.sh`), published as the releases `search-eg2q8-1` and `search-eg2-1` of `fotela-app/fotela`,
and downloaded from there by an administrator in Administration → Search (or by `fotela-search download
--models <dir> eg2q8`), or installed with `fotela search install <dir>/eg2q8/*` into `db/models/`
beside the index. The helper keeps the list of packs and their SHA-256s itself. A pack
is used only after the two known photographs and their descriptions give the vectors stored for it
(`crates/fotela-media/assets/search/`) and each photograph is nearest its own description. The tests
that run it:

```sh
FOTELA_SEARCH_DIR=$PWD/target/release FOTELA_SEARCH_MODELS=<a folder the pack is installed in> FOTELA_TEST_SEARCH=works cargo test --workspace   # or -p fotela-media search, -p fotela-core --test integration search::
```

Place names need no program of their own: `serve` downloads one file of borders into `db/places/`
in the cache folder when an administrator turns them on in Administration → Place names
([place names](../architecture/place-names.md)). `scripts/build-places.sh <dir>` makes that file (a
maintainer's step, needs `uv`), and `scripts/build-landmarks.sh <dir>` the optional one of landmarks,
in `db/places/landmarks/`. The tests against the published files:

```sh
FOTELA_PLACES_FILE=<the published file, unpacked> FOTELA_PLACES_POINTS=<points of scripts/places/check.py> cargo test -p fotela-core --test integration places::   # without both it prints NOT TESTED
FOTELA_LANDMARKS_FILE=<the published file, unpacked> FOTELA_LANDMARKS_POINTS=<points of scripts/places/check_landmarks.py> cargo test -p fotela-core --test integration places::   # the same for landmarks
```

`serve` listens on the loopback interface unless told otherwise. While it runs it holds the data directory alone, so
every command that opens it for writing refuses to start, dry runs included; the page does that work
instead. The commands above marked "only while no server runs" are the same rule, and they name the
settings a running server reads once, at start, but for the watched folders and where it listens,
which an administrator can also change from the page while it runs.
The share address is saved only from the page (an administrator's change of where it listens, kept from the new address within two minutes); `listen set` leaves the one saved as it is, and a `--share-listen` flag is not changed from the page. See [listening](../architecture/listening-and-devices.md) §28.10.

Packaging the archive that ships, and checking it, are in [CI and releases](ci-and-releases.md).
