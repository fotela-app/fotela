---
title: Installing fotela
status: current
last_reviewed: 2026-12-03
applies_to: [install.sh, docker/Dockerfile, docker/compose.yaml]
---

# Installing fotela

There are two ways to install a released fotela: `install.sh`, which installs it for one person on
Linux or macOS and runs it in the background, and the Docker image, for a NAS or a server that
runs containers. Both use the release archives that `.github/workflows/release.yml` builds and
checks ([CI and releases](ci-and-releases.md)). Neither builds anything on the user's machine.

**Not verified yet:** there is no published release, so the download from GitHub and the image
on `ghcr.io` have not been used for real. Everything else on this page was run on 2026-12-03 with
archives built and checked locally: `install.sh` on macOS 27 (arm64, launchd) and Debian 13
(arm64, systemd), against a stand-in for GitHub's release pages; the image on Docker 29 (arm64,
OrbStack). The amd64 image and the push are checked only by CI. Also not tried: the piped
`curl | sh` form itself (the script was run as `sh install.sh`), `--origin` and its account prompt
on Linux, any x86_64 machine, a Linux host folder mounted as `/data`, and on macOS whether the
launchd agent may read a watched folder under `~/Documents` or a backup folder on an external
drive, which macOS privacy settings can deny to a program running in the background.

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
6. Starts `fotela serve` as a service: a systemd user unit (`~/.config/systemd/user/fotela.service`)
   on Linux, a launchd agent (`~/Library/LaunchAgents/app.fotela.serve.plist`, log in
   `~/Library/Logs/fotela.log`) on macOS. On Linux it also enables lingering, so fotela keeps running
   after the user logs out. If that needs root, it prints the `sudo` command instead.
7. Waits until `http://127.0.0.1:8470` answers. The first account is made in the page.

| Option | Meaning |
| --- | --- |
| `--version <v>` | Install this release instead of the latest |
| `--data <dir>` | The data directory |
| `--library <slug>` | The library made in a new data directory. A slug never changes: it names the folder the originals go in |
| `--origin <url>` | Reachable from other devices by this name (repeatable). Listens on every address, and asks for an administrator account in the terminal when there is none, because `serve` refuses to be reachable with no account |
| `--port <n>` | The port, default 8470 |
| `--archive <file>` | Install from a release archive already downloaded |
| `--uninstall` | Stop and remove fotela. The data directory is kept, and its path is printed |

Pass options after `sh -s --` when the script is piped. The choices are saved in
`~/.config/fotela/install.conf`, so running the script again upgrades fotela with the same data
directory, port and names. A run that stops part way starts the old service again.

While the service runs it holds the data directory, so commands that change the data directory
(`account create`, `watch add`, `backup set`) need it stopped first: `systemctl --user stop fotela`
on Linux, `launchctl bootout gui/$(id -u)/app.fotela.serve` on macOS. Running the script again
starts it.

`FOTELA_DOWNLOAD_URL` replaces `https://github.com/fotela-app/fotela/releases`, for a mirror or a
test. The script is POSIX `sh`, checked with `shellcheck -s sh`.

## Docker

The image is `ghcr.io/fotela-app/fotela`: the unchanged folder of the Linux archive on
`debian:trixie-slim`, for `linux/amd64` and `linux/arm64` (`docker/Dockerfile`). Its entry point is
`fotela` under `tini`, and `FOTELA_DATA` is `/data`, a volume. Without `tini`, fotela as PID 1
ignores `docker stop`'s SIGTERM and is killed 10 seconds later. It runs as uid 1000.

The image starts `serve` listening on every address, and `serve` refuses that with no account, so
the first account is made on the command line. With `docker/compose.yaml`:

```sh
docker compose run --rm fotela init /data
docker compose run --rm fotela library create photos
docker compose run --rm -it fotela account create anna --admin   # asks for the password
docker compose up -d
```

- **Names.** Every name a browser or the phone app uses, with the port it sees, goes in an
  `--origin` in `command:`. `localhost:<port inside>` is always accepted, so if you publish another
  port (`9000:8470`), add `http://localhost:9000`. HTTPS is left to a reverse proxy
  ([listening](../architecture/listening-and-devices.md)).
- **The data volume.** On Linux a folder works as well as a named volume (`/srv/photos:/data`,
  owned by uid 1000). With Docker on macOS or Windows a host folder appears in the container as a
  FUSE mount, which fotela refuses for a data directory. Use a named volume there.
- **Other folders.** Mount a watched folder or an external library, and give its path inside the
  container to `fotela watch add` or `library create --external`. A backup folder is mounted the
  same way for `fotela backup set`.
- **Commands** run in a container of their own while the server is stopped:
  `docker compose stop`, then `docker compose run --rm fotela <command>`, then `docker compose up -d`.
- **Upgrading.** `docker compose pull && docker compose up -d`.

A tag `v<version>` pushes `:<version>`, and `:latest` unless the version is a prerelease. This
happens when the tag is pushed, before a person publishes the draft release. The first push makes
the package private on `ghcr.io`, and someone must make it public once.
