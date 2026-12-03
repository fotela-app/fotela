# fotela

A file-first personal photo library. Your originals sit in an ordinary date
tree you can browse without this program; everything else is either a small
JSON file next to them or a cache that can be rebuilt.

Status: **early, not released yet.** There is the on-disk format, a command
line, and a timeline in the browser (`fotela serve`) with accounts and
per-library permissions, uploads from apps, watched folders, external
libraries, a trash and backups. JPEG, PNG, GIF, WebP, HEIC, DNG and video have
thumbnails, and videos play. There are no release downloads yet: build it from
source as below. See `docs/README.md` for the index of how it works.

## Try it

```sh
(cd web && npm ci --ignore-scripts && npm run build)   # the web page; needs Node 24, only to build
cargo build --release
export FOTELA_DATA=~/fotela-data

target/release/fotela init "$FOTELA_DATA"
target/release/fotela library create family
target/release/fotela import ~/Pictures/some-folder --library family
target/release/fotela verify --full
target/release/fotela status
target/release/fotela serve          # then open http://127.0.0.1:8470
```

Without the first line everything still builds and works, except that the
browser shows a page saying that the web page was not built. Node is needed to
build fotela, never to run it.

Importing copies files in; the source folder is never modified. Running the
same import again changes nothing.

## What is on disk

```
originals/family/2019/06/20190612-083100-ab12cd34.heic   the photo, byte for byte
originals/family/2019/06/20190612-083100-ab12cd34.mov    its Live Photo video
originals/family/undated/7f3a9c0e11d2.png                no capture time in the file
meta/family/assets/2019/06/20190612-083100-ab12cd34.heic.json   what is known about it
meta/family/journal/seg-000000000001.jsonl               albums, tags, edits: one JSON line each
db/index.db                                              a cache; delete it and it comes back
derived/family/thumb256-v2-o0/…                          thumbnails; a cache too
.fotela-lock/mode                                        how the directory is locked (flock on a local disk)
.fotela-lock/index_epoch, db/index_epoch                 which index the last writer kept up to date
```

The index and thumbnails must be on a local disk. If the data directory is on
a network share, set `FOTELA_CACHE` to a local folder and they go under
`$FOTELA_CACHE/<instance id>/` instead. A data directory on NFS or SMB is not
supported yet: fotela refuses to open it unless you set `FOTELA_LOCK=flock`,
and even then nothing stops a second fotela process on another machine
(`docs/design.md` §29). If one data directory has used its index from more than one place
(with and without `FOTELA_CACHE`, two caches, two computers), the next command
that writes rebuilds the index rather than trusting an old one.

## Commands

| | |
|---|---|
| `init <dir>` | create a data directory |
| `library create <slug> [--external <dir>]` / `library list` | with `--external`, a library whose photos stay in `<dir>`: fotela indexes them where they are and never creates, changes, renames or removes anything there |
| `import <path> --library <slug>` | import a file or a directory tree |
| `scan --library <slug> [--full] [--accept-empty]` | index the folder of an external library: new files become assets, a moved or renamed file stays the same asset, an asset whose file is gone is tagged `original missing` (and loses the tag when the file is back). Files that look unchanged (size and modification time) are not read again unless `--full` is given; an unreachable or suddenly empty folder stops the scan |
| `verify [--full]` | check originals, sidecars, journal and index against each other; read-only |
| `rebuild` | rebuild the index from `meta/` |
| `repair [--adopt-orphans] [--pair-live-photos [--apply]]` | finish what an interrupted run left behind; with `--pair-live-photos`, find pictures and videos that are the two halves of a Live Photo (the same Apple content identifier) but were imported apart, and merge them |
| `merge <kept> <absorbed> --library <slug> [--apply]` | make one asset out of a picture and the video that belongs to it; no file moves, tags and edits of both end up on the picture; cannot be undone |
| `takeout <dir> --library <slug> [--apply]` | fill in capture time, description, place and favourite from Google Takeout's JSON sidecars, only where an asset has none |
| `time-zone <zone> --library <slug> [--from D] [--to D] [--apply]` | turn capture times Takeout gave in UTC into local times of an IANA zone |
| `reextract --library <slug> [--apply]` | re-read sidecars written by an older metadata extractor (picture sizes from JPEG, PNG, GIF and WebP headers; Apple's content identifier of Live Photos); anything else that would change is listed and left alone |
| `status` | |
| `serve [--port N] [--no-login]` | browse the libraries at `http://127.0.0.1:8470`, this computer only; once an account exists everyone logs in (`--no-login` lets anyone on this computer in as the administrator for that run) |
| `account create <login> [--name N] [--admin]`, `account list` | accounts people log in with; the password is read from standard input; the rest is done on the page |
| `debug dump`, `debug op` | development tools |

`serve` listens on the loopback interface only. While
it runs, commands that write (`import`, `scan`, `repair`, `rebuild`, `library create`, and the `--apply` runs)
refuse to start; stop it with Ctrl-C first. `takeout`, `time-zone` and
`reextract` only report what they would do unless `--apply` is given.

Every command takes `--json`. Exit codes: 0 fine, 1 a problem with the data,
2 usage or environment.

## HEIC

fotela decodes HEIC with a small separate program that is meant to ship with
it, in a folder named `fotela-heif` next to the executable; users install
nothing. There are no release packages yet, so for now build that folder
yourself (needs cmake and a C++ compiler; tested on Linux and macOS, arm64):

```sh
scripts/build-heif-bundle.sh target/release      # creates target/release/fotela-heif/
```

Without it fotela falls back to `heif-dec` or a recent `ffmpeg` on `PATH`,
and failing that shows a placeholder. Whatever it finds has to decode a test
picture correctly before it is used: ffmpeg 7.1, for one, returns only a
corner of an iPhone photo and is refused.

## Video

The viewer plays a video straight from the original (`/o/<asset id>`, with
byte ranges so the browser can seek); fotela does not convert video, so what
the browser cannot play is offered as a download. Video thumbnails are one
frame taken by a decode-only ffmpeg (LGPL-2.1-or-later) that is meant to ship
in a folder named `fotela-video` next to the executable. Build it with (needs
a C compiler, make and curl; about half a minute):

```sh
scripts/build-video-bundle.sh target/release     # creates target/release/fotela-video/
```

Without it fotela falls back to an `ffmpeg` on `PATH`, and failing that shows
a placeholder tile; the video still plays.

## Backup

Backups are made by [restic](https://restic.net), run as a separate program from
a folder named `fotela-backup` next to the executable; `scripts/fetch-restic.sh
target/release` puts the official release there. `fotela backup set <folder>`,
`fotela backup push`, `fotela backup restore --from <folder> <new-data-dir>`;
while the server runs, an administrator does it on the page.

## Development

```sh
cargo test --workspace
cargo test -p fotela-core --test equivalence -- --ignored    # longer property run
cargo run --release -p fotela-core --example bench -- rebuild 100000 100000
cargo deny check
```

Building from source, the checks to pass before a pull request, and the rules on AI use and on
the on-disk format are in [CONTRIBUTING.md](CONTRIBUTING.md). There is one maintainer: bug reports
and small fixes are welcome, and a larger change is agreed in an issue first.

## Licence

Copyright (C) 2026 The fotela authors.

fotela is licensed under the [GNU Affero General Public License, version 3](LICENSE) (`AGPL-3.0-only`), covering the server, the web page, the phone apps and the `fotela-protocol` library. If you run a modified fotela as a service, section 13 asks you to offer the source of your version to the people using it. One additional permission under section 7 ([APP-STORE-PERMISSION](APP-STORE-PERMISSION)) lets a work based on fotela be distributed through app stores, as long as its source is offered without the store's restrictions.

`fotela-raw` links LGPL-2.1 code and carries its own licence (`crates/fotela-raw/LICENSE-LGPL-2.1`, `NOTICE`); the decoders that ship next to fotela bring their own licence files.
