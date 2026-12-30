---
title: fotela on Unraid
status: current
last_reviewed: 2026-12-28
applies_to: [docker/fotela-start, docker/Dockerfile]
---

# fotela on Unraid

fotela runs on Unraid as a Docker app: a form with a folder, an address and a port. It needs fotela
0.2.0 or later.

**Not listed yet:** the app is not in Community Apps. Until it is, fill in the form by hand (**Docker**,
**Add Container**) with the values below.

**What was tried** (2026-12-28, Unraid 7.4.1, the release candidates of 0.2.0): the form, with the values below and a folder on the
pool. The link set the password, an iPhone logged in with the code from the web page and sent a photo. The form then updated the app
from one version to the next: the photo and the phone's login were still there, and the next photo arrived. On an array disk: the same start,
a photo and a restart, with commands instead of the form. A path to a pool that does not exist, and `/mnt/user`, are refused.
Not tried: "The first photos" below on Unraid itself, an Android phone, the mover, a second path for backups.

## The form

| Field | Value |
| --- | --- |
| Repository | `ghcr.io/fotela-app/fotela:latest` |
| Network type | Bridge |
| Extra parameters (advanced view) | `--user 99:100` |
| WebUI (advanced view) | `http://[IP]:[PORT:8470]` |
| Port: container `8470` | `8470`, or another that is free |
| Path: container `/data` | the folder for the photos, below |
| Variable `FOTELA_ORIGIN` | `http://192.168.1.20:8470`, with your server's IP address and the port above |

`latest` is the newest finished release. With `rc` in its place Unraid offers each release candidate as an
update, and then the finished release: for a server to try things on ([which version](installing.md#docker)).
With a number in its place it offers none.

`99:100` is `nobody:users`, who owns the files in Unraid's shares. Unraid makes a new folder for them.

### Which folder

**One pool or one array disk, never `/mnt/user`.** For example `/mnt/cache/fotela` or `/mnt/disk1/fotela`. fotela
refuses `/mnt/user`, because a file that is being replaced there is missing for a moment
([what was measured](../architecture/locking.md#295-phase-0-measuring-on-a-real-nfs)).

- **Keep the mover away from it.** The first folder of the path is a share. In that share's settings set its
  secondary storage to **None**. The mover would take files from the path fotela knows.
- **Check that the pool exists.** `/mnt/cache` is only there when a pool is called `cache`. A path to a pool that does not
  exist lies in memory; fotela refuses it, as everything would be gone after a restart.
- **Room.** The originals, the thumbnails and the index are all in this folder, so the library is as large as that disk or pool
  allows.
- **It is not a backup.** Parity protects against a broken disk, not against a deleted file. Give the container a second path for a
  backup folder on another disk, and set it up in Administration → Backup.

Photos that are already in a share can stay there. Add the folder as another path, read only, and make an
[external library](../architecture/external-libraries.md) of it. For these `/mnt/user` is meant to work, since fotela only reads them; it
was not tried.

### Which address

fotela answers only at the addresses in `FOTELA_ORIGIN`, a space between two. The **WebUI** button goes to the
server's IP address, so that one has to be among them:

```
http://192.168.1.20:8470 http://tower.local:8470
```

The first one is what the link in the log begins with. When you change the port, change it here too.

## The first password

Click fotela's icon, then **Logs**. The log has a link that sets the password of the account `admin`. Open it, choose a
password, and log in. The link works once, for 24 hours. A restart of the app makes a new one until there is a password.

## The first photos

After the first login the page asks where the photos come from: a phone, a folder, a Google Photos export, or files from this
computer. "Not now" goes on to the empty library, whose **Bring photos in** leads back.

For a folder or an export, give the container the folder first: **Edit**, **Add another Path**, for example container path
`/import` and the share as host path. An export is only read, so **Read Only** is right for it. Then choose `/import` on fotela's page.

## When it does not start

The last line of the log says why.

| The log says | |
| --- | --- |
| `is on a FUSE mount` | The folder is under `/mnt/user` |
| `is in memory` | The pool or disk in the path does not exist |
| `no folder is given` | The path for `/data` is empty |
| `FOTELA_ORIGIN is empty` | The address is empty |
| `is not empty` | The folder has other files in it: choose a new one |
| `Permission denied` | The folder does not belong to 99:100: `chown 99:100 <folder>` in Unraid's terminal |
| The page says `this server is not reached by that name` | The address in the browser is not in `FOTELA_ORIGIN` |

## Commands

fotela's commands need the app stopped, and run in a container of their own. In Unraid's terminal, to set a new password for
`admin`:

```sh
docker run --rm -it --user 99:100 -v /mnt/cache/fotela:/data ghcr.io/fotela-app/fotela account password admin
```
