---
title: Installing fotela
status: current
last_reviewed: 2026-12-26
applies_to: [install.sh, docker/Dockerfile, docker/fotela-start, docker/compose.yaml, docker/compose.worker.yaml, docker/compose.households.yaml, scripts/build-mac-app.sh]
---

# Installing fotela

There are two ways to install a released fotela: `install.sh`, which installs it for one person on
Linux or macOS and runs it in the background, and the Docker image, for a NAS or a server that
runs containers, and for Windows, which has no release of its own. Both use the release archives that `.github/workflows/release.yml` builds and
checks ([CI and releases](ci-and-releases.md)). Neither builds anything on the user's machine.
A third, for a person on a Mac who does not use a terminal, is [the Mac app](#the-mac-app), which
is built by hand and attached to the release.

**Tried with the published release:** on 2026-12-19 `0.1.0` was installed from GitHub with the
piped `curl | sh` on macOS 27 (arm64, launchd) and on clean Debian 13 machines (systemd), arm64 and
x86_64, the x86_64 one emulated on a Mac: it served the page with every helper included, took
photos, was installed again over itself, and was removed with the photos kept. On both Debian
machines it also took over an install of `0.1.0-rc.1` with its photos. The arm64 image was pulled
from `ghcr.io` without a login and used; on x86_64 (emulated) the images of the two release
candidates were.

**Not verified yet:** `--origin` and its account prompt on Linux, an x86_64 computer that is not
emulated, a Linux host folder mounted as `/data`, a photo worker used from another computer (it was
reached from the same one only), the search model downloaded by the Compose example, and on macOS whether the launchd agent may read a
watched folder under `~/Documents` or a backup folder on an external drive, which macOS privacy
settings can deny to a program running in the background. Taking over an install from before
fotela kept where it listens in the data directory (2026-12-04) was run on macOS 27 (arm64) only,
against stand-ins for `launchctl` and `systemctl`.

## What the computer needs

Searching photos by describing them is optional, and needs memory and disk space on the computer
search runs on, which may be another one ([search](../architecture/search.md)):

| Search model | Memory: at least | Recommended | Disk |
|---|---|---|---|
| EmbeddingGemma 2 (8-bit), the one offered | 2 GB | 4 GB | 0.9 GB |
| EmbeddingGemma 2, which it took the place of | 4 GB | 8 GB | 1.8 GB |

Below the minimum fotela does not begin to use the model, downloaded or installed from its files, and
Administration → Search says so. A computer sold with 2 GB passes, though it says a little less. Below 8 GB a
switch to another model is made one photo at a time with the model in use waiting, so that the two
are never in memory together. The model is not part of the release: an administrator downloads it
in Administration → Search (from the fotela project's release on GitHub, the only connection fotela
makes for it), or installs it from its files with `fotela search install` on a computer without a
connection.

**An upgrade to the 8-bit model.** A fotela that uses EmbeddingGemma 2 because nobody chose another moves
to the 8-bit form by itself: it downloads it, looks at every photo once more in the background, and
answers searches with the model before until all are done. Then an administrator can delete that one in
Administration → Search. A fotela whose administrator chose a model stays with it. A search helper on
another computer has to be upgraded first; until then search goes on as it was.

**The processor.** fotela looks at it by itself. On an Intel or AMD processor without the AVX2 and
FMA instructions (most made before 2013 by Intel or before 2015 by AMD, and some Pentium, Celeron and
Atom models made years later) the model runs, but slowly, and Administration → Search says so before the download. It can be used all
the same: photos are looked at in the background at the lowest priority, and Administration → Search says
about how long is left. To shorten that, choose a higher speed there, or run search on another
computer (below).

## The install script

```sh
curl -fsSL https://raw.githubusercontent.com/fotela-app/fotela/main/install.sh | sh
```

It runs as the person who will own the photos, never as root, because a user-level service keeps
the data directory owned by that person and needs no administrator rights. It:

1. Picks the archive for this computer: `linux-x86_64`, `linux-arm64` or `macos-arm64`. It
   refuses Intel Macs and Linux with musl (Alpine), which have no archive.
2. Downloads the latest release (GitHub redirects `releases/latest` to the newest tag that is
   neither a draft nor a prerelease) and its `SHA256SUMS`, and installs nothing that does not
   match.
3. Runs the new `fotela --version`, so an archive that cannot run here is refused before anything
   changes.
4. Stops the running service, puts the folder at `~/.local/share/fotela` and a link at
   `~/.local/bin/fotela`. The bundled helpers are found beside the real file, through the link
   ([Running fotela](running-fotela.md)).
5. Makes the data directory (`--data`, else `$FOTELA_DATA`, else `~/fotela-data`) and its first
   library (`--library`, default `photos`) when there is none. It refuses a folder that is
   neither empty nor a data directory.
6. Saves where fotela listens in the data directory with `fotela listen set`, when `--port` or
   `--origin` is given, or an install from before put them in the service (below).
7. Starts `fotela serve`, with no option, as a service: a systemd user unit
   (`~/.config/systemd/user/fotela.service`) on Linux, a launchd agent
   (`~/Library/LaunchAgents/app.fotela.serve.plist`, log in `~/Library/Logs/fotela.log`) on macOS.
   On Linux it also enables lingering, so fotela keeps running after the user logs out. If that
   needs root, it prints the `sudo` command instead.
8. Waits until fotela answers where it listens (`http://127.0.0.1:8470` unless told otherwise).
   The first account is made in the page.

| Option | Meaning |
| --- | --- |
| `--version <v>` | Install this release instead of the latest |
| `--data <dir>` | The data directory |
| `--library <slug>` | The library made in a new data directory. A slug never changes: it names the folder the originals go in |
| `--origin <url>` | Reachable from other devices by these names (repeatable; they replace the names saved). Listens on every address, and asks for an administrator account in the terminal when there is none, because `serve` refuses to be reachable with no account |
| `--port <n>` | The port, default 8470 |
| `--archive <file>` | Install from a release archive already downloaded |
| `--uninstall` | Stop and remove fotela. The data directory is kept, and its path is printed |

Pass options after `sh -s --` when the script is piped. The data directory is kept in
`~/.config/fotela/install.conf`, and where fotela listens in the data directory itself (the
`[serve]` table of `config.toml`, [listening](../architecture/listening-and-devices.md) §28.9),
where the page changes it too (Administration, Address) and `fotela listen set` while the service is
stopped. So running the script again upgrades fotela with the same data directory and leaves where
it listens as it is; `--port` changes the port and keeps the names, `--origin` changes the names
and keeps the port, and a trusted proxy saved is kept either way. A run that stops part way starts
the old service again.

An install by a script from before kept the port and names in `install.conf` and on the
service's command line, where a flag wins over the saved setting and the page shows it as set on
the command line, not to be changed there. The next run of this script saves them with
`fotela listen set`, writes the service without them, and keeps only the data directory in
`install.conf`; fotela listens where it did.

While the service runs it holds the data directory, so commands that change the data directory
(`account create`, `watch add`, `backup set`) need it stopped first: `systemctl --user stop fotela`
on Linux, `launchctl bootout gui/$(id -u)/app.fotela.serve` on macOS. Running the script again
starts it.

`FOTELA_DOWNLOAD_URL` replaces `https://github.com/fotela-app/fotela/releases`, for a mirror or a
test. The script is POSIX `sh`, checked with `shellcheck -s sh`.

## Docker

**This is how the image starts from 0.2.0 on.** For 0.1.0 use
[its own guide and Compose file](https://github.com/fotela-app/fotela/blob/v0.1.0/docs/guides/installing.md#docker): with an empty data
directory it does not start by itself.

The image is `ghcr.io/fotela-app/fotela`: the unchanged folder of the Linux archive on
`debian:trixie-slim`, for `linux/amd64` and `linux/arm64` (`docker/Dockerfile`). Its entry point is
`docker/fotela-start` under `tini`, and `FOTELA_DATA` is `/data`, a volume. Without `tini`, fotela as PID 1
ignores `docker stop`'s SIGTERM and is killed 10 seconds later. It runs as uid 1000, or as any other
with `--user`. On Unraid it is an app to install from a form: [fotela on Unraid](unraid.md).

With `docker/compose.yaml`, after its `FOTELA_ORIGIN` is set to the address you open fotela at:

```sh
docker compose up -d
docker compose logs fotela      # has a link that sets the first password
```

**Started without arguments, the image serves.** While the data directory has no account it first makes
what is missing: the data directory, a library `photos`, and an administrator who has no password yet
(`admin`, or the name in `FOTELA_ADMIN`). The log then has a link that sets the password. It works once,
for 24 hours; a restart makes a new one until there is a password, and none after. Whoever reads the log
before you can use the link, so open it at once where others can. For the link the script turns on the
[operator's socket](../architecture/operator-channel.md), inside the container, in `config.toml`.

**Started with arguments, it is `fotela` with them**, and nothing is made. So a Compose file from before
0.2.0, with a `command:`, works as it did. A new one that needs a `command:`, for `--trust-proxy` say, is started once
without it; or make the three by hand with `docker compose run --rm -it fotela` and `init /data`, `library create photos`
and `account create <login> --admin`.

| Variable | |
| --- | --- |
| `FOTELA_ORIGIN` | Every address fotela is reached by, a space between two. `http://localhost:8470` when it is not set; empty is refused |
| `FOTELA_ADMIN` | The login name of the first administrator, `admin` when it is not set. It counts only when the account is made |

Before anything is made in the folder for `/data`, it is refused when it is in memory, on a FUSE mount, or not given at all.
In that last case Docker keeps the photos in a volume without a name, which the container of the next image does not get.

An administrator who forgot their password stops the container and sets a new one:
`docker compose stop`, then `docker compose run --rm -it fotela account password <login>`, then
`docker compose up -d`.

- **Names.** Every name a browser or the phone app uses, with the port it sees, goes in `FOTELA_ORIGIN`,
  or in an `--origin` where there is a `command:`. They stay outside the data directory, as a port inside a
  container means nothing outside it, and the page shows where fotela listens but does not
  change it there. `localhost:<port inside>` is always accepted, so if you publish another
  port (`9000:8470`), add `http://localhost:9000`. HTTPS is left to a reverse proxy
  ([listening](../architecture/listening-and-devices.md)).
- **The data volume.** On Linux a folder works as well as a named volume (`/srv/photos:/data`,
  owned by uid 1000). With Docker on macOS or Windows a host folder appears in the container as a
  FUSE mount, which fotela refuses for a data directory. Use a named volume there.
- **Other folders.** Mount a watched folder, an external library or a Google Photos export, and choose its
  path inside the container on the page, which asks for the first photos after the first login. On the
  command line it goes to `fotela watch add`, `library create --external` or `fotela migrate --from takeout`. Immich's photos
  can be shown the same way: [fotela beside Immich](beside-immich.md). A backup folder is mounted the
  same way for `fotela backup set`.
- **Commands** run in a container of their own while the server is stopped:
  `docker compose stop`, then `docker compose run --rm fotela <command>`, then `docker compose up -d`.
- **Upgrading.** `docker compose pull && docker compose up -d`.
- **An encrypted data directory** ([running fotela](running-fotela.md); a draft, keep no photo only
  there) needs two more lines under the service: `stdin_open: true`, since the passphrase comes on
  standard input, and `shm_size: 2gb`, since photos and parts of videos are decoded in memory and a container has 64 MB
  for that unless told. Make it with `docker compose run --rm -it fotela init --encrypted /data`.
  Its first account is made by hand too: `docker compose run --rm -it fotela account create <login> --admin`.
  After each start fotela waits, and nothing is served, until it gets the passphrase:
  `docker attach --sig-proxy=false <container>`, the passphrase and Enter (it shows on
  the screen as you type), then Ctrl-C, which leaves fotela running. The memory counts towards the
  container's limit.
- **Search on another computer.** The same image runs the search helper for a fotela whose
  computer is too small for the model ([search](../architecture/search.md)); the service is in
  `docker/compose.yaml`, commented out. Its key, certificate, token and models are in the volume
  `/models`; it prints its pairing code when it starts (`docker compose logs fotela-search`, or
  `fotela-search pair --models /models`). Keep a copy of `key.der` and `certificate.der` from
  `/models/remote`: without them the helper does not start. An administrator gives fotela the helper's address
  (`host:8471`) and the code, with their password again (`POST /api/admin/search/helper`), then
  downloads the model there from Administration → Search. Without a connection, install it from its
  files in a mounted folder, naming each file of the pack:
  `docker compose run --rm -v "$PWD/pack:/pack" fotela-search install --models /models /pack/<file>...`. Only a fotela with that code is answered;
  publish the port only where fotela can reach it.
- **One search helper for several households.** Where one server runs a fotela for each of several
  households, one helper can answer the searches of all, with the model in memory once. Install the
  model as above, then start the service with `--shared` after its `command`. For each household
  run `docker compose exec fotela-search fotela-search household add <label> --models /models`; it
  prints `fs1.<token>.<fingerprint>` once. Put the token alone in a file that household's container
  can read, and in its `config.toml` the `[search_helper]` table
  ([search](../architecture/search.md)), then start it again. `household remove <label>` ends its
  access at once. A search is then at most 100 characters, and the shared helper takes no photos:
  new ones are found by search once a [photo worker](#photo-workers) has given them their vectors.
  [Several households on one server](#several-households-on-one-server) sets up both.

**Which version.** The word after the colon says it:

| Image | What it is |
| --- | --- |
| `ghcr.io/fotela-app/fotela:latest` | The newest finished release |
| `ghcr.io/fotela-app/fotela:rc` | The newest release candidate, or the finished release once that is out. For a server to try things on, not for the only copy of your photos: no test checks that one can go back to the version before |
| `ghcr.io/fotela-app/fotela:<version>` | That version and no other, for example `0.1.0`. It never changes, so Docker and Unraid find no update for it |

A tag `v<version>` pushes `:<version>`, and then moves `:latest` and `:rc` to it where they are due;
neither goes back to an older version (`scripts/image-labels.sh`). This happens when the tag is pushed,
before a person publishes the draft release. The package is public since 2026-12-19.

`scripts/test-container.sh <image>` starts an image in each of these ways and checks what it makes, prints and refuses.
`release.yml` runs it on the image it has built, before one is pushed.

## Photo workers

Making thumbnails, finding faces and reading photos for search is most of fotela's work. A photo
worker does it on another computer, for one fotela or several; the server keeps the photos, writes
everything and answers searches ([photo workers](../architecture/workers.md)). Nobody needs one: without
it fotela does the work itself.

**Whoever runs the worker's computer can see the photos** while they are worked on. Run it on a computer
of your own, or of somebody you would show them to. It keeps none
([what it protects against, and what not](../../crates/fotela-worker/README.md#who-can-see-the-photos)).

`fotela-worker` is in the Linux archives and the Docker image. `docker/compose.worker.yaml` runs it as it
is meant to be run: one photo of one household at a time, nothing writable but its own volume, photos in
memory only, and no answer from outside to anything it sends by itself. On the worker's computer:

```sh
docker compose -f compose.worker.yaml run --rm models    # the search model, 0.9 GB; leave it out for no search
docker compose -f compose.worker.yaml up -d
docker compose -f compose.worker.yaml exec worker fotela-worker household add home --data /worker
```

The last prints a pairing code once: `fw1.<token>.<fingerprint>`. On the server, put the token alone in a
file outside the data directory that only fotela's user can read, add this to `config.toml` in the data
directory, and start fotela again:

```toml
[[workers]]
address = "worker.example:8472"
fingerprint = "<the last part of the code>"
token_file = "/run/secrets/fotela-worker"
```

fotela's log then says what the worker takes, and Administration → Search and each library's faces say so when
photos wait for it.

- **Memory.** 2 GB at least with the search model, 3 GB recommended: under a limit of 2 GB, JPEGs of 48
  megapixels got their thumbnails, vectors and faces; under 1.5 GB the search helper was ended at its start
  and the worker went on without search (2026-12-24, ARM, SFace, one photo at a time). An original of up to 1 GB is
  held in memory too while it is worked on.
- **More photos at once.** Run more containers, each with its volume, port and `[[workers]]` entry.
  `--places` above 1 lets the photos of two households be decoded side by side in one container, and
  `connections` above 1 is of use only with it.
- **Where the port is open.** Publish it only where fotela reaches it. A connection without a household's
  token is told nothing, and what is sent is encrypted.
- **Connections out.** The worker makes none. The Compose file leaves out address translation, so that
  nothing outside can answer the container; to stop it from sending anything at all, drop new
  connections from its network in the computer's firewall.
- **The key.** Keep a copy of `key.der` and `certificate.der` from the volume `worker-data`. With another
  certificate every household has to pair again.
- **Upgrading.** Upgrade the workers first, then the server. A new worker still reads photos for the search
  model of the version before; an old one may not know a new server's model, and photos then wait. When a
  release has another version of the face model, faces are looked for again once every worker has it.
- **When the search model changes**, as from EmbeddingGemma 2 to its 8-bit form: take the new Compose file,
  run its `models` once more, then `up -d --force-recreate worker` (a worker looks at its models when it
  starts). Leave the model before it in the volume until every fotela has moved over: new photos
  need it until then. In `compose.households.yaml` the worker is given one model's folder; mount
  `/models/eg2` beside `/models/eg2q8` in the same way for that time, and run `up -d --force-recreate search`
  too.
- **Taking one away.** Remove its entry from `config.toml` and start fotela again. While an entry is
  there, fotela waits for that worker with what only it might do.
- **`household remove home`** ends a household's access at once.

## Several households on one server

`docker/compose.households.yaml` runs two fotelas on one server with one shared search helper and one
photo worker. Each household has its own data volume, its own tokens and its own network, and the
households cannot reach each other. It needs Docker 26 or later (a volume's subfolder is mounted).

```sh
f() { docker compose -f compose.households.yaml "$@"; }
mkdir -m 700 secrets && touch secrets/one-search secrets/one-worker secrets/two-search secrets/two-worker
f run --rm models                                   # the search model, once
for h in one two; do
  f run --rm fotela-$h init /data
  f run --rm fotela-$h library create photos
  f run --rm -it fotela-$h account create admin --admin
done
f up -d search worker
for h in one two; do
  f exec search fotela-search household add $h --models /models     # prints fs1.<token>.<fingerprint>
  f exec worker fotela-worker household add $h --data /worker       # prints fw1.<token>.<fingerprint>
done
```

Put each token into its file in `secrets/` (`one-search`, `one-worker`, …), readable by uid 1000, and the
fingerprints into each household's `config.toml`:

```sh
f run --rm -T --entrypoint sh fotela-one -c 'cat >> /data/config.toml' <<'EOF'
[search_helper]
address = "search:8471"
fingerprint = "<the last part of the fs1 code>"
token_file = "/run/secrets/one-search"

[[workers]]
address = "worker:8472"
fingerprint = "<the last part of the fw1 code>"
token_file = "/run/secrets/one-worker"
EOF
f up -d
```

Tried on 2026-12-24 with these files and an image built here (Docker 29, ARM): both households got
thumbnails, vectors and faces from the one worker, each found only its own photos, neither reached the
other, and the worker and the search helper could connect to nothing outside.

A third household is the same again: a service, a volume, two secrets, two networks, and the search helper
and the worker joined to its inner network. The worker gives each household about a minute when several
have photos waiting.

### When somebody else is the administrator

Each household's administrator can by default change how their fotela is set up: where it listens,
where it backs up to, which folders of the server it reads. To keep that to yourself, add this to
`config.toml` in the household's data directory and start their fotela again:

```toml
[fixed]
settings = ["all"]
```

They still invite people, share, empty the trash and start backups. The page shows what you set as set by
whoever runs the server, and shows how much their fotela keeps on disk instead of the computer's memory
and disk. `serve` prints what is fixed when it starts. Name single settings instead of `all` to leave the
others open ([the names](../architecture/fixed-settings.md)). Make their first library yourself, as above:
with `libraries` fixed the page cannot.

To see from outside whether a household's fotela is well and when its last good backup was made, name a
socket in the same file, in a folder that is there and is not in the data directory:

```toml
[operator]
socket = "/run/fotela/operator.sock"
```

In a container, give the service that folder with `tmpfs: ["/run/fotela:uid=1000,mode=0700"]`. Then
`fotela operator state` answers while their fotela runs, for example with
`f exec fotela-one fotela operator state --json`. It names no photo, person or library
([what it answers](../architecture/operator-channel.md)).

The same table can stop every change while the photos can still be looked at and downloaded, for example
before you move a household to another server. Add `look_only = true` to it and run
`f exec fotela-one fotela operator reload`; `look_only = false` and another `reload` end it.

With the socket there you need not choose their administrator's password either. Make the account with
`--no-password`, start their fotela, and send them the link this prints, with the server's address before
it and the login name of the account:

```sh
f run --rm fotela-one account create anna --admin --no-password     # instead of account create above
f exec fotela-one fotela operator first-link                        # once it runs
```

The link works once and for 24 hours. Make another if it ran out; the one before stops working.

## The Mac app

Fotela.app is for a person who never opens a terminal (Apple silicon; the app asks for macOS 13
or later, and was run on macOS 27 only). They
open the disk image, drag Fotela into Applications and open it. The app asks once where the photos
go (`~/Fotela` unless they choose another folder), makes it a data directory, starts `fotela serve`
and opens the page, whose first-run wizard creates the administrator's account. From then on the app
lives in the menu bar, starts at login, and stops `fotela serve` when it quits. How it works:
[the Mac app](../architecture/mac-app.md).

```sh
sh scripts/build-mac-app.sh 0.2.0      # on an Apple silicon Mac, from the top of the repository
```

The script builds the page and the release programs, packs the same folder as the `macos-arm64`
archive (`fotela`, `fotela-raw`, the HEIC and video decoders, restic, the face helper with YuNet
and SFace, the search helper without a model, and their licences) into the app, and writes `apps/mac/target/release/bundle/macos/Fotela.app` and
`apps/mac/target/release/bundle/dmg/Fotela_<version>_aarch64.dmg`. It needs Node 24 for the page
and, for the decoders, what the release needs (the helpers built under `target/release` as
[running fotela](running-fotela.md) says, or built by the script); it installs Tauri's command line
(`cargo tauri`) with cargo when that is missing.

- **Signing.** A release's app is signed with a Developer ID and notarised by Apple, which the
  build script does when it is given the certificate and an API key
  ([CI and releases](ci-and-releases.md#the-mac-app)). On 2026-12-18 Apple accepted a build of the
  app and its disk image, and `spctl` accepted both on the Mac that built them; no copy has been
  downloaded yet. Built without the certificate, the app is signed ad hoc, and macOS stops such a
  copy when it comes from the internet.
- **With `install.sh`.** Use one or the other on a Mac. Both serve on port 8470: while the launchd
  agent of `install.sh` runs, the app shows fotela's own sentence ("cannot serve on
  127.0.0.1:8470: Address already in use") in its menu, with **Try again**.
- **Where it keeps things.** The chosen folder is a plain fotela data directory, which the command
  line can use while the app is quit. The app's settings are in
  `~/Library/Application Support/app.fotela.mac/`, the server's log in
  `~/Library/Logs/Fotela/serve.log`, the login item in `~/Library/LaunchAgents/app.fotela.mac.plist`.
- **Updating.** **Check for updates…** in its menu looks for a newer release, asks, and installs it.
  It looks only when it is clicked ([how](../architecture/mac-app.md#updating)).
- **Removing it.** Quit it from its menu, uncheck **Start at login** first (or delete the login
  item's file), and move Fotela.app to the Bin. The photos stay in their folder.
- **Not verified yet:** opening the downloaded app (Gatekeeper accepts the published disk image and
  the app in it, 0.1.0, 2026-12-19); an installed app updating itself to a release; the window and the menu have
  not been used by a person; the login item at a real login has not been tried. What was checked
  on 2026-12-11 is in [the Mac app](../architecture/mac-app.md#not-done-not-verified).
