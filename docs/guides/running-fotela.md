---
title: Running fotela
status: current
last_reviewed: 2026-12-01
applies_to: [crates/fotela/src/main.rs, scripts/build-heif-bundle.sh, scripts/build-video-bundle.sh, scripts/fetch-restic.sh, scripts/probe-nfs-target.sh, scripts/test-nfs.sh, crates/fotela/src/backup_cli.rs]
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
target/release/fotela library create trips --external ~/Pictures/Trips   # an external library: the folder is indexed in place, never written to
target/release/fotela scan --library trips [--full] [--accept-empty]     # index it; again after the folder changed
target/release/fotela watch add ~/PhoneSync --library family [--delete-after-import]   # a watched folder; also `watch list`, `watch remove <dir>`; only while no server runs
target/release/fotela watch run [--once]   # import what appears there, without the web server (`serve` does the same while it runs)
target/release/fotela verify --full   # also `rebuild`, `repair [--adopt-orphans]`, `status`; `debug routes` prints every route and what it needs
target/release/fotela backup set <dir> [--external] [--password-stdin]   # where backups go (an existing folder, empty or already holding this data directory's backup); also `backup unset|push [--accept-gone]|status`; only while no server runs (the page has a button)
target/release/fotela backup list|verify [--full]|prune [--apply] --from <dir>   # the backup folder alone, also while a server runs; `backup restore --from <dir> <new-data-dir> [--at ID] [--external-to DIR] [--full]`
target/release/fotela serve [--no-login] # http://127.0.0.1:8470 (`--port N` for another); the only process using the data directory while it runs; --no-login lets anyone on this computer in as the administrator for that run
target/release/fotela serve --listen 0.0.0.0:8470 --origin http://nas.local:8470   # reachable from other devices: needs an account and every name it is reached by; behind a reverse proxy: --listen 127.0.0.1:8470 --origin https://photos.example --trust-proxy 127.0.0.1
target/release/fotela device list [--login anna]   # the devices (phone apps) logged in to accounts; also `device revoke <device_id>`; only while no server runs
echo 'the password' | target/release/fotela account create anna --admin [--name Anna]   # an account (the first must be an administrator); also `account list`; only while no server runs
target/release/fotela takeout <takeout-dir> --library family [--apply]   # fill missing metadata from Takeout sidecars
target/release/fotela time-zone America/New_York --library family [--from D --to D] [--apply]
target/release/fotela reextract --library family [--apply]   # rewrite sidecars written by an older metadata extractor
target/release/fotela trash add <asset-id>... --library family   # also `trash list`, `trash empty [--older-than 30d] [--apply]`; `fotela restore <asset-id>... --library family` takes assets out of the trash; `serve --empty-trash` empties daily what is 30 days old (never without the flag)
target/release/fotela merge <picture-id> <video-id> --library family [--apply]   # one asset out of a picture and its video
target/release/fotela repair --pair-live-photos [--apply]    # merge Live Photo halves imported apart, by Apple's content identifier
```

Where the data directory lives (design §29; read by every command):

```sh
export FOTELA_CACHE=/var/lib/fotela-cache   # db/ and derived/ go under <cache>/<instance_id>/; required when the data directory is not on a local disk
export FOTELA_LOCK=auto                     # the default: flock on a local disk; lease on NFS/SMB (design §29.9; mount hard,actimeo=1); FUSE refused. FOTELA_LOCK=flock forces flock, with a warning off a local disk
export FOTELA_FS_CHECKS=warn                # or strict: an unsupported directory fsync found by the probe is then fatal
scripts/probe-nfs-target.sh <dir-on-the-mount> a|b   # phase 0: run at the same time on two Linux clients of one NFS export
scripts/test-nfs.sh [test-name]              # Linux, root, kernel NFS server running: exports a temp folder to localhost, mounts it twice, runs crates/fotela/tests/nfs.rs on it (FOTELA_TEST_NFS=works); without that variable those tests print NOT TESTED
```

The helpers that ship beside the executable are built or fetched separately (the HEIC decoder needs cmake) and land under the git-ignored `target/`:

```sh
scripts/build-heif-bundle.sh target/release      # creates target/release/fotela-heif/
scripts/build-video-bundle.sh target/release     # creates target/release/fotela-video/ (decode-only LGPL ffmpeg, ~30 s)
scripts/fetch-restic.sh target/release           # creates target/release/fotela-backup/ (the official restic, pinned by SHA-256)
```

Packaging the archive that ships, and checking it, are in [CI and releases](ci-and-releases.md).
