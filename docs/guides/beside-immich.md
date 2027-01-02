---
title: fotela beside Immich
status: current
last_reviewed: 2027-01-01
applies_to: [docker/compose.yaml, crates/fotela-store/src/external.rs, crates/fotela-core/src/scan.rs]
---

# fotela beside Immich

You can look at your Immich photos in fotela without moving them. Immich goes on running, its photos
stay where they are, and fotela gets its folders **read only**. To stop, remove fotela: nothing of
Immich's was changed.

fotela reads the photo and video files and nothing else of Immich. **Albums, the names of people,
descriptions, favourites, and dates or places you corrected in Immich do not come along.** fotela
cannot bring those over from Immich yet.

**What was tried** (2027-01-01): Immich 4.0.1 and the release candidate 0.2.0-rc.5 in Docker on one
computer, with 36 made-up and free files of two people. Before and after fotela's first scan the names, sizes,
times and bytes in Immich's photo folders were the same. Not tried: a large library, a real one, Immich 3,
Unraid (also with Immich's folder under `/mnt/user`), a folder of the host with Docker on macOS or Windows,
Immich on another computer, Immich's locked folder.

## 1. Find Immich's folder

It is `UPLOAD_LOCATION` in the `.env` file beside Immich's `docker-compose.yml`. Immich's example says
`./library`, which is a folder beside that file: you need its full path. In it, two folders hold originals:

| Folder | What is in it |
| --- | --- |
| `upload` | The originals, unless Immich's storage template is on. The file names are long codes |
| `library` | The originals when the storage template is on, in folders by date and under their own names |

**Give fotela both, and not the folder above them.** Beside them are `thumbs` and `encoded-video`,
Immich's small pictures and converted videos, which fotela would show as photos of their own. With both
folders, fotela also follows the files when the storage template is turned on later and
Immich moves them from one to the other. With `upload` alone, they would all count as missing then.

## 2. Start fotela

In a new folder, take [`docker/compose.yaml`](../../docker/compose.yaml), set `FOTELA_ORIGIN` to the
address you will open fotela at, and add two lines under `volumes:` of the service `fotela`, with
your own `UPLOAD_LOCATION` in place of `/srv/immich`:

```yaml
    volumes:
      - fotela-data:/data
      - /srv/immich/upload:/immich/upload:ro
      - /srv/immich/library:/immich/library:ro
```

`:ro` makes them read only, so fotela could not change them if it tried. Then:

```sh
docker compose up -d
docker compose logs fotela      # has a link that sets the first password
```

Open the link, choose a password, and log in as `admin`. fotela listens on port 8470 and Immich on
2283, so both can run on one computer.

## 3. Show the photos

1. The first visit asks whether to look for duplicates, and where your photos come from. Choose **Not now** for both.
2. Open **Administration → Libraries → New library…**.
3. Type a short name, `immich` for example, choose **In a folder of your own**, and give `/immich` as the folder.
4. Press **Create**, open the new library, and press **Scan now**.

The first scan reads every file once. The photos are then under **Photos**, in the library you made.
Only administrators see it until you press **Share…**.

**Look before you share it.** fotela knows nothing of Immich's accounts or of what is archived or hidden there:
whoever sees this library sees every photo in the two folders, of every person who uses Immich.

## What to know

- **New photos come with the next scan.** fotela does not scan by itself: press **Scan now** again. It
  reads only what is new or moved.
- **Everybody's photos are in one library.** Immich keeps each person's files in a folder of their
  own, so you can make a library of each, but then only of the one folder, `upload` or `library`,
  that is in use.
- **A photo with no date in its file** is under **No date**, even when Immich shows one.
- **Immich's trash is shown.** A photo in it is still in the folder. Once Immich has deleted it for good, the next
  scan tags it `original missing`, and **Checks and trash** reports its file as missing
  (`external-missing`) each time. To end that, find these photos under **Tags**, put them in fotela's trash, and empty it.
- **Live Photos are two items**, a photo and a video. Those of an iPhone can be joined while fotela is stopped:
  `docker compose run --rm fotela repair --pair-live-photos --library immich`, and again with `--apply`. This
  was not tried with Immich's folder.
- **Deleting in fotela only hides.** The file stays in Immich.
- **fotela's backup leaves these photos out** unless you choose **Include external libraries**.
- **Faces, search and duplicates** are found by fotela itself. They use the processor as Immich's own do, so
  let one finish before you start the other on a small computer.

When a scan says that files could not be read, fotela's user may not read them. In the container
that is user 1000. Immich makes its files readable by everybody, so this happens only where the permissions were changed.

## Stopping

`docker compose down -v` in fotela's folder removes fotela and **everything fotela keeps, photos you
uploaded to it too**. Immich and its photos stay as they are.

How such a library works: [external libraries](../architecture/external-libraries.md).
