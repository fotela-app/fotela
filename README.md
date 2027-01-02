<p align="center">
  <img src="web/src/icon/icon.svg" width="72" height="72" alt="">
</p>

<h1 align="center">fotela</h1>

<p align="center">
  <strong>Your family's photos, on a computer you own.</strong>
</p>

<p align="center">
  <a href="https://github.com/fotela-app/fotela/releases/latest"><img src="https://img.shields.io/github/v/release/fotela-app/fotela?label=release&color=2f5d50" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-2f5d50" alt="Licence: AGPL-3.0"></a>
</p>

<p align="center">
  <a href="https://fotela.app">Website</a> ·
  <a href="#install">Install</a> ·
  <a href="docs/README.md">Documentation</a> ·
  <a href="https://github.com/fotela-app/fotela/releases">Releases</a>
</p>

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/readme-photo-page-dark.webp">
  <img src="docs/assets/readme-photo-page-light.webp" width="100%" alt="fotela's photo page: a father and his small daughter in a field, the Info panel beside the photo with caption, rating, date, file and tags, and a strip of the neighbouring photos below.">
</picture>
</p>

fotela is a photo library the whole household shares: one program to set up, an account for each
person, and backups built in. Your originals sit in an ordinary date tree you can browse without
fotela. Nothing is uploaded anywhere, and there is no subscription.

> [!IMPORTANT]
> fotela is early: use it as an experiment, and keep another copy of every photo you put in it.

## Install

### On a Mac

[Download Fotela for Mac](https://fotela.app/download/mac) (Apple silicon, macOS 13 or later),
drag it into Applications and open it. It asks once where the photos go, opens the page where you
make the first account, and from then on lives in the menu bar.

### On Linux or macOS, with one command

For the person who will own the photos, on Linux (x86_64, arm64) or macOS (Apple silicon):

```sh
curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh
```

It puts fotela in `~/.local/share/fotela`, makes a data directory at `~/fotela-data`, and runs
fotela in the background (systemd or launchd) at http://127.0.0.1:8470, where you make the first
account. Run it again to upgrade. To remove fotela and keep your photos:

```sh
curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh -s -- --uninstall
```

### On Windows, a NAS or a server, with Docker

Take [`docker/compose.yaml`](docker/compose.yaml), set `FOTELA_ORIGIN` in it to the address you will
open fotela at, and run:

```sh
docker compose up -d
docker compose logs fotela
```

The log has a link that sets the first password. Open it, then log in as `admin`. On Unraid, fotela is
[an app with a form](docs/guides/unraid.md). Do you have Immich? Run
[fotela beside it](docs/guides/beside-immich.md), on the same photos, and nothing of Immich's changes.

Reaching fotela from your phone and other computers, and every other option (another data
directory, ports, volumes), is in [Installing fotela](docs/guides/installing.md).

## Why fotela

- **Your photos stay ordinary files.** Each original is kept byte for byte, named by when it was
  taken. What is known about it is a small JSON file, and everything a person decides (albums,
  tags, names) is a line of JSON in a journal. The database is only a cache: delete it and it comes
  back.
- **A library for the household, not one person.** Each person has an account. A library is
  shared with each person or with a group, and a face named once is named for everyone.
- **One program, nothing else to install.** The helpers for iPhone photos, video, faces, search
  and backup come in the same folder. There is no database server and no containers to keep in
  step.
- **Your source folders are left alone.** Importing copies photos in: the folder they came from is
  never changed, and a second import adds nothing. A folder can also be indexed where it is, and
  fotela never writes to it.
- **Moving in keeps what you did.** From Google Photos, a Takeout export brings the photos with
  their albums, favourites, descriptions, dates and places. fotela first shows what would come,
  and importing the same export again adds nothing.
- **Backups are built in.** Choose a drive in Administration and press Back up now. A backup holds every
  photo and everything decided about them, can be locked with a password, and is restored whole
  with one command.

Which way in is for what:

| You have | Use |
|---|---|
| A library in Google Photos | Administration, Imports |
| Photos on a phone | The fotela app: click your name, then Add a phone |
| A folder that keeps getting photos, from a phone's sync app say | Administration, Imports |
| Photos in a folder that should stay where they are, [Immich's](docs/guides/beside-immich.md) too | Administration, Libraries: an external library |
| Some photos to add once | Upload them on the page, or `fotela import <folder>` where fotela runs |

This is what a library looks like on disk:

```
originals/family/2019/06/20190612-083100-ab12cd34.heic          the photo, byte for byte
originals/family/2019/06/20190612-083100-ab12cd34.mov           its Live Photo video
meta/family/assets/2019/06/20190612-083100-ab12cd34.heic.json   what is known about it
meta/family/journal/seg-000000000001.jsonl                      albums, tags, edits: one JSON line each
db/index.db                                                     a cache; delete it and it comes back
```

## Where it stands

| Working now | Still to come |
|---|---|
| Photographs and videos from any phone or camera | Going on with an upload after the page was closed |
| Libraries a family shares, with an account for each person | A link that shows photos to people who have no account |
| Albums, and a link through which guests add their photos | A map of where pictures were taken |
| Phone apps for iPhone and Android that upload in the background | Backups on a schedule, and to another computer |
| Faces, so you can find a person years later | Bringing a library over from Immich or Apple Photos |
| Search by describing the picture, with a model you choose to download | |
| Moving in from Google Photos with a Takeout export, albums and details included | |
| Copies and similar shots found, for you to decide which to keep | |
| The town and the landmark where a photo was taken, looked up on your own computer | |
| Uploading from the browser, and folders that pick up new pictures on their own | Encryption of the library itself, so a stolen computer is no use to a thief |
| A bin that keeps what you delete for thirty days | |
| Backups to a drive you choose, with a password if you want one, and restoring from them | |

JPEG, PNG, GIF and WebP are read directly; HEIC, DNG and video through the helpers that ship with
fotela.

## Find your way

- **Every command and flag,** from `import` to `backup restore`, and how to build the helpers:
  [running fotela](docs/guides/running-fotela.md).
- **How the files are kept, and what will never change:**
  [the on-disk format](docs/reference/on-disk-format.md) and
  [the overview](docs/architecture/overview.md).
- **Something not working:** [open an issue](https://github.com/fotela-app/fotela/issues).
  A security problem: [SECURITY.md](SECURITY.md).
- **Everything else:** every document is listed in [docs/README.md](docs/README.md).

## Build from source

```sh
(cd web && npm ci --ignore-scripts && npm run build)   # the page; Node 24, only to build
cargo build --release
```

Then [running fotela](docs/guides/running-fotela.md) takes you from `fotela init` to
`fotela serve`. A release includes the HEIC, video and backup helpers; in a build from source,
that page also says how to make them.

## Contributing

There is one maintainer: small fixes are welcome, and a larger change is agreed in an issue first.
The checks to pass before a pull request, and the rules on AI use and on the on-disk format, are in
[CONTRIBUTING.md](CONTRIBUTING.md).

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
their own licence files ([HEIC](docs/architecture/heic.md), [DNG](docs/architecture/dng.md),
[video](docs/architecture/video.md), [backup](docs/architecture/backup.md)).
