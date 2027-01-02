---
title: Version numbers
status: current
last_reviewed: 2027-01-01
applies_to: [Cargo.toml, .github/workflows/release.yml, scripts/build-mac-app.sh, apps/mac/tauri.conf.json, crates/fotela-protocol/src/lib.rs, crates/fotela-protocol/src/instance.rs, crates/fotela-index/src/lib.rs]
---

# Version numbers

fotela has one release version, `MAJOR.MINOR.PATCH` in the syntax of
[Semantic Versioning 2.0](https://semver.org/spec/v2.0.0.html). Each part answers one question
for the person who runs fotela:

- **PATCH:** "Is anything different?" No. Fixes only.
- **MINOR:** "Is there something new?" Yes, and going back to an older release still works.
- **MAJOR:** "Must I do something, or is there no way back?" Yes, and the release notes say what.

Everything that ships in a release carries this number. The formats and the interface have
version numbers of their own (see [The other version numbers](#the-other-version-numbers)), and
a release names any of them that changed.

The user agreed to these rules on 2026-12-12.

## Where the number is

- **`Cargo.toml`** (`[workspace.package] version`) holds it. Every crate of the workspace takes it,
  so `fotela`, `fotela-raw` and `fotela-faces` say the same number. `fotela --version` prints it.
- **The tag** `v<version>` makes a release. `release.yml` refuses a tag that differs from
  `Cargo.toml`, and one whose code was not [tested in full](../guides/ci-and-releases.md).
- **The archives** are named `fotela-<version>-<target>`. The Docker image is tagged
  `:<version>`.
- **The Mac app** gets it from `scripts/build-mac-app.sh <version>`, which refuses a version
  whose `MAJOR.MINOR.PATCH` is not the one in `Cargo.toml`. **About fotela** shows it, and updates
  compare it. The version in `apps/mac/tauri.conf.json` and `apps/mac/Cargo.toml` is only for
  development builds, and is kept equal to `Cargo.toml`'s.
- **Bundled programs** (`heif-dec`, ffmpeg, restic, the face models) keep their upstream
  versions. The `MANIFEST.txt` in each helper's folder of an archive names them.
- **The phone apps** (`fotela-apps`) have their own versions. They never look at the server's
  release version: they ask `GET /api/v1` for interface versions and features, as
  [the app contract](app-contract.md) says, because a server can be older or newer than the app.

## What each part allows

A release raises the part for the largest change it contains.

| Change | Part |
| --- | --- |
| A bug fix, a faster path or a clearer message. Nothing new to learn and nothing new recorded | PATCH |
| A bundled program updated with the same output | PATCH |
| A new journal operation, a new `field.set` field, or a new sidecar field | MINOR |
| A new command, flag, `config.toml` key, route under `/api/v1`, or feature word in `GET /api/v1` | MINOR |
| A new interface version (`/api/v2`) while the one before it is still answered | MINOR |
| `SCHEMA_VERSION` raised (the index is rebuilt at the next start) | MINOR, or PATCH when a fix needs it |
| `EXTRACTOR_VERSION` raised (`reextract` can rewrite sidecars) | MINOR |
| A bundled program updated with different output, such as different thumbnails | MINOR |
| `format_version` raised: older releases refuse to open the data directory | MAJOR |
| An interface version no longer answered, so older phone apps stop working | MAJOR |
| A command, flag, `config.toml` key or route removed, or its meaning changed | MAJOR |
| An upgrade that needs a step by hand, such as moving a folder | MAJOR |

Three reasons for this table:

- **Going back must work within a major.** A person who upgrades and dislikes the result
  installs the release before it. This works because an older build skips what it does not know:
  `rebuild` skips and counts an unknown operation, a reader ignores an unknown field, and an
  index whose `SCHEMA_VERSION` differs is rebuilt ([the on-disk format](on-disk-format.md)
  §5.4). What the newer release recorded is kept, but the older one does not show it. A change
  that breaks this is a MAJOR change. Going back has been checked once, with the `rating` field
  (2026-12-10). No test checks it for every release.
- **A major release is a decision about a person's data.** Everything in
  [what must never change](what-must-never-change.md) is frozen, so raising `format_version`
  needs the user's decision before it can need a major release.
- **Removing something breaks a person's scripts.** `what-must-never-change.md` lets the code
  change command-line arguments freely. For a person's scripts, a removed flag is a breaking
  change all the same, so it counts as MAJOR here.

## Before 1.0

`0.y.z` releases shift each meaning one place to the right, as Cargo does: the MINOR does the
MAJOR's job and the PATCH does the MINOR's. So a release that breaks something is `0.(y+1).0`,
and a release with new features and fixes is `0.y.(z+1)`. The data rules hold in `0.x` too: the
on-disk format has been frozen since P0, whatever the version says.

1.0.0 is the first release where both of these are true (the user's decision, 2026-12-12):

- The app contract's promise is in force. It starts with the first phone app release.
- A person can install fotela without a terminal on every platform it supports.

## Releases between releases

- **`Cargo.toml` on `main` names the next release**, not the last one. A release is the commit
  that is tagged. The next change raises the PATCH, and a change that needs a larger part raises
  that one if `main` does not already name it. This keeps development builds in order: they are
  `<next>-dev.<commit>` (`release.yml` outside a tag), and SemVer orders `0.2.0-dev.abc1234` after
  `0.1.0` and before `0.2.0`.
- **Pre-releases** are `<version>-beta.<n>` or `<version>-rc.<n>`, made from a tag like any
  release. GitHub marks them as pre-releases, so nothing a person has installed picks one up:
  `install.sh` and the Mac app's updates read only the latest release that is not a pre-release,
  and Docker's `:latest` skips them. A person gets one only by asking: by number
  (`install.sh --version`, `:<version>`), or with Docker's `:rc`, which goes from each release
  candidate to the next and to the finished release (the user's decision, 2026-12-28). A beta is had
  by its number only.
- **A release never goes backwards.** The Mac app installs only a version greater than its own.
  A bad release is followed by a new PATCH, never by moving a tag.

## The other version numbers

Each of these counts one format or interface on its own. A release that raises one says so in its
notes. None of them goes down.

| Number | Where | What it counts | Raising it means |
| --- | --- | --- | --- |
| `format_version` | `instance.json`, `fotela_protocol::FORMAT_VERSION` (1) | The whole on-disk format | A build that finds a newer one refuses to start. MAJOR |
| `v` | Each sidecar, journal record, segment header, `accounts.json`, `backup.json` | That document's format | A change to the meaning of a field it already has. A new field does not raise it. Frozen at 1 ([what must never change](what-must-never-change.md)) |
| `SCHEMA_VERSION` | `fotela_index::SCHEMA_VERSION` (23) | The index's tables | Each build rebuilds an index made by another. Free to change |
| `EXTRACTOR_VERSION` | `fotela_protocol::EXTRACTOR_VERSION` (5) | What `import` reads from a file | `reextract` rewrites the `exif` of older sidecars ([reextract](../architecture/reextract.md)) |
| Interface version | `/api/v<n>`, listed by `GET /api/v1` | The routes the phone apps use | Within a version, things are only added. The server answers the current version and the one before it ([the app contract](app-contract.md)) |
| Feature words | `features` in `GET /api/v1` | Which routes exist | Words are only added |
| An asset's `version` | Timeline items, `?v=` on `/t/` | One asset's pictures | A thumbnail address with it can be cached forever |

## Not done

- `fotela --version` prints `Cargo.toml`'s version as it is: a development build does not say
  `-dev`, only its archive's name does.
- No test checks that a release can go back to the one before it.

## Options not chosen

- **A version for each part (server, Mac app, helpers).** One number is what a person reports
  and what the updater compares. The parts ship together and are never mixed.
- **Calendar versions (`2026.12`).** They say when a release was made, not whether going back
  works. A person who runs their own server needs to know the second thing.
- **Raising the MAJOR for an interface or format change that older builds can read.** Additions
  are the normal case for both, and the rules above already keep older builds working.
