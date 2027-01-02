---
title: Settings an administrator cannot change
status: current
last_reviewed: 2026-12-30
applies_to: [crates/fotela-core/src/config.rs, crates/fotela/src/auth.rs, crates/fotela/src/serve.rs, crates/fotela/src/resources.rs, crates/fotela/tests/fixed.rs, web/src/screens/console/]
---

# Settings an administrator cannot change

Whoever runs a server for somebody else can fix settings, so that the library's administrator
invites people, shares albums and empties the trash, but does not change how the server is set up
(OpenSpec `fixed-settings`). The names are in `config.toml`, which whoever runs the server writes and
`serve` only reads:

```toml
[fixed]
settings = ["listen", "folders"]   # or ["all"]
```

Without the table nothing is fixed, as on a computer of one's own, except that
[`[operator]`](operator-channel.md) fixes `listen`.

## What each name covers

| Name | Refused |
| --- | --- |
| `listen` | `POST /api/admin/listen`, `/api/admin/listen/confirm` |
| `backup` | `POST /api/backup/folder`. A backup to the folder that is set still starts |
| `search` | `POST /api/admin/search/model`, `/packs/remove`, `/download/cancel`, `/helper`. The indexing speed can still be chosen |
| `faces` | `POST /api/admin/faces/model`, `/download/cancel`, `/models/remove`. Finding faces can still be turned on and off for a library ([faces](faces.md#the-servers-model)) |
| `places` | `POST /api/admin/places/on`, `/cancel`, `/off`, and the same three under `/api/admin/places/landmarks/`. The state (`GET /api/admin/places`) is still answered, and a file that is there goes on being used ([place names](place-names.md)) |
| `folders` | Everything that names a folder of the server: `GET /api/admin/folders`, `POST /api/admin/folder-dialog`, `/api/admin/watch`, `/watch/change`, `/watch/remove`, `/api/admin/migrate`, `/api/backup/copy`, and `POST /api/admin/libraries` with `external_root` |
| `libraries` | `POST /api/admin/libraries`, and `POST /api/v1/invitations` with `own_library`, or inviting would be the way around it |
| `computer` | Nothing. It hides the computer, see below |

`all` is every name, also those a later version adds, so that an update opens nothing.

## How it is refused

- **The route table says it.** `Route::fixed_by` names the setting a route changes, and the guard asks
  `App::refuse_fixed` after `auth::decide` let the request in. So somebody not logged in still gets
  401 and a member 403 `not_allowed`, the same as on any server. `fotela debug routes` prints the
  column, and `what_each_route_needs_is_exactly_this` pins it.
- **Two refusals depend on the body**, `external_root` and `own_library`: their handlers ask
  `App::refuse_fixed` themselves before they do anything.
- **The answer is 403 with the code `fixed`**, for everybody: an administrator, their device, a server
  without accounts, and one started with `--no-login`.
- **The command line is not bound by it.** Whoever can use it can also edit the file.
- **An invitation made before** `libraries` was fixed still makes the library it promised.

## A mistake in the file

`serve` reads the table once, when it starts. A name it does not know, or a table it cannot read,
stops it from starting (`FixedSettings`, `Instance::fixed_settings`), because a misspelt name would
otherwise leave a setting open unnoticed. A misspelt table (`[fixd]`) looks like a key of a newer
fotela, which is kept and not refused. So `serve` prints what is fixed when it starts, and with
`--json` the announcement has `fixed`.

## Hiding the computer

A server shared by households has figures that say something about the others. With `computer`:

- `GET /api/admin/server` has `data_dir: null`, and in it and in `GET /api/v1/server` the processor,
  memory and disk are 0 or `null`. **The keys stay**, because the contract says they are always
  there and the phone apps cannot read the answer without them. `cpu_cores: 0` is how a client knows.
- What fotela itself keeps (`originals_bytes`, `thumbnails_bytes`, `index_bytes`) is still told, and
  the page shows its total where the computer's gauges were.
- The free room of a disk is left out of `GET /api/backup/backups`, `GET /api/admin/migrate` and
  `GET /api/admin/folders`, and the memory and the slow processor of search's computer out of `GET /api/admin/search/model`.

A path an administrator needs for something else is still shown: the backup folder, a watched folder.

## The page

`GET /api/admin/server` has `fixed`, the names in force. Each screen shows the setting with "Set by
whoever runs this server." where its button was (`useFixed` and `FixedNote` in
`web/src/screens/console/parts.tsx`). With `libraries` fixed, the first-run wizard cannot make the first
library: whoever runs the server makes it with `fotela library create`.

## A restored copy

`[fixed]` belongs to the place and not to the library, so a restore sets it aside in
`config.toml.restored` as it does `[serve]`, and says so (`fixed_set_aside`). A family that takes its
library home can change every setting there.

## The sign-in service

`[sign_in]` ([signing in with a sign-in service](outside-sign-in.md)) is no name of `[fixed]`: nothing on the
page or in the API changes it, or ties an account to an id there.

## Not verified

The iPhone and Android apps show zeros where the computer is hidden. That was read from their code
and not tried on a phone.
