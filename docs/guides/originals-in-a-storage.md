---
title: Keeping the originals in a storage
status: current
last_reviewed: 2026-12-27
applies_to: [crates/fotela/src/originals_cli.rs, crates/fotela-core/src/config.rs, crates/fotela-store/src/s3/]
---

# Keeping the originals in a storage

An encrypted library can keep its original photos and videos in an S3-compatible storage, so that the
server needs a small disk only. The storage gets sealed files and cannot read them. Thumbnails, the
index and everything people decided stay on the server.

**Keep a backup in a folder of your own, and keep no photo only here.** The encrypted format is a draft
that no cryptographer has reviewed ([running fotela](running-fotela.md)). The files in the storage are
of no use without the data directory on the server: it says which file is which photo.

## What you need

- **An encrypted data directory** (`fotela init --encrypted`), on Linux or macOS. A library that is not
  encrypted cannot do this.
- **A bucket, and a key that may read, write, list and delete in it.** Give fotela a key of its own
  that reaches this bucket only.
- **A storage that passes the check below.** Many call themselves S3-compatible and do not refuse to
  replace a file, which fotela relies on.

Set no rule in the bucket that removes files after some time. fotela removes what was purged itself.

## 1. Put the key into a file

The key's id is the first line and its secret the second. Only the account that runs fotela should be
able to read the file:

```sh
install -m 600 /dev/null /etc/fotela/storage-key   # then write the two lines with an editor
```

## 2. Check the storage

```sh
fotela originals check --endpoint https://s3.example --region auto --bucket family-photos --key-file /etc/fotela/storage-key
```

It makes a few files, about 60 MB, in a folder of its own and removes them again. Go on only when it ends
with exit code 0. When it says that the region is wrong, it also says which one the storage expects:
give that one here and in the next step.

## 3. Turn it on

Do this before the first photo is imported. Add the table to `config.toml` in the data directory:

```toml
[originals]
endpoint = "https://s3.example"
region = "auto"                          # "auto" when left out
bucket = "family-photos"
folder = "fotela"                        # "fotela" when left out
key_file = "/etc/fotela/storage-key"     # an absolute path
# waiting_gb = 20                        # how much may wait on the server's disk
```

Each data directory needs a folder of its own. Then start `fotela serve` as usual.

A new photo is stored on the server's disk first and counts as safe there. fotela sends it to the
storage in the background, and the copy here goes once the storage has it and the thumbnail is made.
Administration › System says how much still waits.

**A library that has photos already** does not open with the new table, because its photos would move
without anybody having been asked. Take the table out again, stop the server, and move the library
through a backup:

```sh
fotela backup set /mnt/backup && fotela backup push
fotela backup restore --from /mnt/backup /srv/fotela-new --originals storage \
  --endpoint https://s3.example --region auto --bucket family-photos --key-file /etc/fotela/storage-key
```

The new data directory has the table. Keep the old one until you have seen your photos in the new one.
On the page, Administration › Backup › Restore… does the same.

## Backups

A backup fetches every original from the storage once and keeps a sealed copy in the backup folder, so
the folder needs room for all of them, and the first backup takes as long as the download. Later ones
fetch only what is new. A restore can put the originals on the disk or into a storage
([backup §34.8](../architecture/backup.md)).

## Moving to another server

1. Stop the server.
2. Run `fotela originals status`. Go on when it says that every original is in the storage. Otherwise
   start the server again and give it time.
3. Copy the data directory and the key file to the new server.
4. There, run `fotela originals take-over`, then start `fotela serve`.

Only one server may use a folder. One that finds that another has taken it over stops, and deletes
nothing there.

## When something is wrong

- **The storage is away.** Timelines, albums and thumbnails go on. Videos and full-size photos do not open until
  it answers again. New photos wait on the server's disk, and when there is no more room for
  them, phones keep theirs and send them later.
- **The key was changed.** Write the new one into the key file and start the server again.
- **Administration › System and the log say what is wrong** in every other case
  ([when the storage does not work](../architecture/encrypted-mode.md#when-the-storage-does-not-work)).
- **A photo is missing or damaged in the storage.** Administration › Backup finds it and puts it back from a
  backup.

## What was tried

On 2026-12-27, on one Mac and without TLS, with versitygw 1.12 and 613 made-up files, one of them a
video of 150 MB: moving, opening, a jump into the video, a backup, putting back a removed and a damaged
file, a copy into another folder, restores to the disk and into the storage, taking over, purging, and
the storage going away and coming back. rclone's server and Garage 2.1.0 fail the check. No storage on
the internet was tried yet, and no library of real size.
