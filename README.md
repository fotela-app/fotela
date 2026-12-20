# fotela

A file-first personal photo library. Your originals sit in an ordinary date tree you can browse
without this program; everything else is a small JSON file next to them or a cache that can be
rebuilt. It is for one household: a family's photographs on a computer that household owns, an
account for each person, no third party in between.

## Where it stands

fotela is early. 0.1.0 is the first release: use it as an experiment, and keep another copy of every
photo you put in it.

| Working now | Still to come |
|---|---|
| Photographs and videos from any phone or camera | Phone apps that upload in the background |
| Libraries a family shares, with an account for each person | A link that shows photos to people who have no account |
| Albums, and a link through which guests add their photos | A map of where pictures were taken |
| Faces, so you can find a person years later | Backups on a schedule, and to another computer |
| Search by describing the picture, with a model you choose to download | Bringing a library over from Immich or Apple Photos |
| Uploading from the browser, and folders that pick up new pictures on their own | Encryption of the library itself, so a stolen computer is no use to a thief |
| A bin that keeps what you delete for thirty days | |
| Backups to a drive you choose, with a password if you want one, and restoring from them | |

## Install

On Linux (x86_64, arm64) or macOS (Apple silicon), for the person who will own the photos:

```sh
curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh
```

It puts fotela in `~/.local/share/fotela`, makes a data directory at `~/fotela-data`, and runs
fotela in the background (systemd or launchd) at http://127.0.0.1:8470, where you make the first
account. Run it again to upgrade. To remove fotela and keep your photos:

```sh
curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh -s -- --uninstall
```

On Windows, and on a NAS or a server that runs containers, use Docker. Take [`docker/compose.yaml`](docker/compose.yaml) and run, once:

```sh
docker compose run --rm fotela init /data
docker compose run --rm fotela library create photos
docker compose run --rm -it fotela account create <login> --admin
docker compose up -d
```

Options (another data directory, reaching fotela from other devices, ports, volumes) are in
[Installing fotela](docs/guides/installing.md).

## Build it from source

```sh
# the web page; needs Node 24, only to build
(cd web && npm ci --ignore-scripts && npm run build)
cargo build --release
export FOTELA_DATA=~/fotela-data

target/release/fotela init "$FOTELA_DATA"
target/release/fotela library create family
target/release/fotela import ~/Pictures/some-folder --library family
target/release/fotela verify --full
target/release/fotela status
# then open http://127.0.0.1:8470
target/release/fotela serve
```

Without the `npm` line everything still builds, but the browser says the web page was not built;
Node is needed to build fotela, never to run it. Importing copies files in, so the source folder is
never modified and a second import changes nothing.

## What is on disk

```
originals/family/2019/06/20190612-083100-ab12cd34.heic   the photo, byte for byte
originals/family/2019/06/20190612-083100-ab12cd34.mov    its Live Photo video
originals/family/undated/7f3a9c0e11d2.png                no capture time in the file
meta/family/assets/2019/06/20190612-083100-ab12cd34.heic.json   what is known about it
meta/family/journal/seg-000000000001.jsonl               albums, tags, edits: one JSON line each
db/index.db                                              a cache; delete it and it comes back
derived/family/thumb256-v2-o0/…                          thumbnails; a cache too
```

`.fotela-lock/` and the `index_epoch` files say how it is locked and which index the last writer
kept current. A directory on a network share needs `FOTELA_CACHE` on a local disk and works for one
computer only ([running fotela](docs/guides/running-fotela.md),
[locking](docs/architecture/locking.md)).

## What you can do

Every flag is in [running fotela](docs/guides/running-fotela.md), the page to keep open. Every
command takes `--json`; exit codes 0 fine, 1 a problem found in the data, 2 usage or environment.

| | |
|---|---|
| `import`, `library create` | bring pictures in, into one library or several |
| `library create --external`, `scan` | index a folder where it is, and never write to it |
| `watch add`, `watch run` | pick up what appears in a folder on its own |
| `serve` | the timeline, the viewer and the accounts, at `http://127.0.0.1:8470` |
| `verify`, `rebuild`, `repair` | check the files against each other, and recover |
| `takeout`, `time-zone`, `merge`, `trash` | fill in metadata, fix capture times, join a Live Photo, delete for thirty days |

`serve` listens on loopback only until it is told otherwise: `--listen` and `--origin`, `fotela listen set`,
or an administrator in Settings → Server open it to other devices
([listening and devices](docs/architecture/listening-and-devices.md)). While a server runs it alone
may write: the writing commands refuse to start, and the page does that work.

## Media and backups

JPEG, PNG, GIF and WebP go straight in. HEIC, DNG and video come from helpers, and backups from
restic: four separate programs in folders next to the executable, so users install nothing. DNG is
built with `cargo build`, which puts `fotela-raw` beside the binary. A release has all four. In a
build from source, the other three are made by these scripts (cmake and a C++ compiler for the
first; a C compiler, make and curl for the second):

```sh
scripts/build-heif-bundle.sh target/release      # creates target/release/fotela-heif/
scripts/build-video-bundle.sh target/release     # creates target/release/fotela-video/
scripts/fetch-restic.sh target/release           # creates target/release/fotela-backup/ (restic)
```

**HEIC** is decoded by `fotela-heif` (tested on Linux and macOS, arm64), **DNG** by `fotela-raw`.
**Video** plays straight from the original with byte ranges, its thumbnail one frame from the
decode-only LGPL ffmpeg in `fotela-video`. **Backup** is [restic](https://restic.net) in
`fotela-backup`: `fotela backup set <folder>`, then `backup push` and `backup restore`, or a button
on the page for the administrator. A helper is used only once it decodes a test picture correctly;
before that, or with none installed, the page draws a placeholder cell and the file itself is still
there. HEIC and video fall back to a program on `PATH`; `fotela-raw` and restic are never looked
for there. Licences:
[HEIC](docs/architecture/heic.md), [DNG](docs/architecture/dng.md),
[video](docs/architecture/video.md), [backup](docs/architecture/backup.md).

## Development

```sh
cargo test --workspace
cargo test -p fotela-core --test equivalence -- --ignored    # longer property run
cargo run --release -p fotela-core --example bench -- rebuild 100000 100000
cargo deny check
```

The checks to pass before a pull request, and the rules on AI use and on the on-disk format, are in
[CONTRIBUTING.md](CONTRIBUTING.md). There is one maintainer: small fixes are welcome, and a larger
change is agreed in an issue first. Every document is indexed in [docs/README.md](docs/README.md).

## Licence

Copyright (C) 2026 The fotela authors.

fotela is licensed under the [GNU Affero General Public License, version 3](LICENSE)
(`AGPL-3.0-only`), covering the server, the web page, the phone apps and the `fotela-protocol`
library. If you run a modified fotela as a service, section 13 asks you to offer the source of
your version to the people using it. One additional permission under section 7
([APP-STORE-PERMISSION](APP-STORE-PERMISSION)) lets a work based on fotela be distributed
through app stores, as long as its source is offered without the store's restrictions.

`fotela-raw` links LGPL-2.1 code and carries its own licence
(`crates/fotela-raw/LICENSE-LGPL-2.1`, `NOTICE`); the decoders that ship next to fotela bring
their own licence files.
