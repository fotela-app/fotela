---
title: Importing from another photo service
status: current
last_reviewed: 2026-12-24
applies_to: [crates/fotela-sources/src/, crates/fotela-core/src/bring/, crates/fotela-index/src/brought.rs, crates/fotela/src/migrate_cli.rs, crates/fotela/src/moving.rs]
---

# Importing from another photo service

fotela has one importer for moving a library in from another photo service with what the service knows about it: albums, favourites, descriptions, dates, places, ratings, tags and names of people. The command `fotela migrate --from <service> <folder> --library <slug> [--apply]` runs it (`crates/fotela/src/migrate_cli.rs`): a check, unless `--apply` is given. While `serve` runs, an administrator starts it ([In `serve`](#in-serve)). The services it takes are the list `fotela_sources::OFFERED`, which holds one, [Google Takeout](#google-takeout) (`takeout`).

It is not for a folder of photos:

| You have | Use |
| --- | --- |
| A folder that keeps getting photos | [A watched folder](watched-folders.md) |
| A folder that should stay where it is | [An external library](external-libraries.md) |
| A folder to copy in once | [`fotela import`](../reference/commands.md) |
| A library in another photo service | `fotela migrate`, which is this importer |

`fotela-sources` holds what reads a service. `fotela-core/src/bring/` holds everything that is the same for every service, and `bring` is its entry point.

## A source

A source reads one export and implements the trait `Source` (`fotela-sources/src/lib.rs`):

- `about` gives its id and the service's name. The id never changes, because what the source recorded is found again by it.
- `look` comes first. It says whether the folder is what it should be, and what cannot come along.
- `next` gives the photos, a few hundred or a folder at a time. It can also give more about the photo with a given key (`Item::More`), and a sentence for the person about what it found while listing (`Item::Note`), which goes into the report after the notes of `look`.
- `open` gives the bytes of one file.

A source describes and hands over bytes. It is given nothing to write to the library with. `fotela-sources` depends on `fotela-protocol` and on no other crate of fotela, so code in it has no way to call the store, the index or the journal. A test (`crates/fotela-sources/tests/rules.rs`) looks through its text for calls that write a file or open a connection; that finds a mistake, not somebody who hides one, so a new source is still read in review.

A source has two ways to fail. `Trouble::This` says that one file cannot be had. `Stop` says that nothing more can be had.

## A run

Before a run, the command checks the folder (`Instance::export_rules`): it must not contain, or lie in, the data directory, the cache folder or a watched folder whose files are removed after import.

`bring(hands, source, slug, apply, go_on)` imports into one library. With `apply` false it is a check: it writes nothing and reports what would come. An external library is refused.

1. **Listing.** It calls `look`, then `next` until the list is empty. A `Stop` here ends the run, and nothing is imported or recorded.
2. **Files**, in batches closed at the same size as an import's ([write order](write-order-and-recovery.md) §6.2). For each file, name and size come first: the content is read and hashed only when the library has a file of that name and size, which a check does only where the library has several files of them. A new file is staged beside the writer (`UploadArea::stage`), and `Instance::import_staged` imports the batch. Before it stages a batch, the run wants room for the batch and 256 MiB more. Where free space is not known (not Unix, so Windows) it does not ask. A file with more or fewer bytes than the source announced counts as unreadable.
3. **Decisions.** It records what the source says, 200 photos at a time, on the photos it just imported and on those the library had already.

The run is not on the writer thread. It asks for the library through `Hands`, one batch at a time: `Hands` is the `Instance` itself in a command, and the `Writer` in a server, so that other writes get in between.

`go_on` is asked before every batch. Trouble with a source or a full disk is a line of the report (`stopped`, `unreadable`), and never an error inside `Writer::run`, because that would stop the writer for good.

A run that ended early is finished by running it again. What it brought stays. What it records depends on why it ended:

- A source that stops while it gives files: the run still records the values of the photos it brought.
- No room, a disk that cannot be written to, or a person's stop, during the files: the run records no values.

## What is recorded

Only what fotela lacks is recorded, through ordinary journal operations.

- **The first place that has a value decides.** A value fotela has already (from the file or from a person) is kept. Where a source says several things about one photo, the first one counts.
- **Albums, tags and names add up.** A favourite can only be turned on.
- **What a person undid stays undone.** A run of the same source must not bring back a removed tag, a cleared description or a deleted album. The rest of the index forgets these, so two tables remember them: `brought_asset` (a tag, field, favourite or album that an importer recorded on an asset) and `brought_album` (an album that an importer made). `apply_record` fills both from journal records whose actor is an importer's, so they are a function of the journal like every other row. An album that a person deleted is not made again. This holds per source: another source may record the same thing.
- **The trash stays the trash.** A photo in the trash is not restored, and nothing is recorded on it. A purged photo stays gone.
- **A time in UTC stays UTC.** A source that knows only the moment gets it recorded with offset 0 and the tag `time zone unknown`, as [Takeout](takeout-and-time-zones.md) does. A source that doubts a time gives a tag of its own that says why.
- **Names become tags** `people/<name>`.

The actor of the operations is `takeout` for a source with the id `takeout`, and `migrate:<id>` for every other. `fotela takeout` records as `takeout` too, so the tables hold what it recorded as well. A photo's sidecar does not say which service it came from: `import_staged` writes the source kind `dir`.

## The report

`BringReport` counts each file of the source in exactly one place: new, already there, another copy, in the trash, purged, left out by the source, not a photo, unreadable, or not reached. It also counts the values recorded or not, lists the new albums, and gives the hints for choosing a time zone.

A check goes by names and sizes (`Pass::foresee`). It is an estimate, and the page and the command say so; an import compares contents, and its numbers are exact. A check takes a file for:

- one the library has, when the library has a file of that name and size (when it has several, they are different photos, and the check reads the file to tell which it is);
- another copy, when an earlier file of the source has the same name, size and time taken (as the source gives it).

Until 2026-12-29 a check read and hashed all of these files. On a real export of 97 GB that was 52 GB, which the import then read again. So a check can say more or less than an import then does:

- A copy that has another name or time, a purged photo, and a file that is no photo or cannot be read, count as new.
- Two photos with one name, size and time count as one. The import brings both. So a check that finds nothing new is no proof, and the page still offers the import then.
- A date or a place counts as recorded even when the new file turns out to have its own.

## Google Takeout

The source with the id `takeout` (`fotela-sources/src/takeout/source.rs`) reads a Takeout export of Google Photos that is already unpacked. It gives one folder of the export at a time. It gives everything about a photo at once, so it never uses `Item::More`.

**What counts as one.** A folder is Google's when a JSON file in it describes a photo (it has `photoTakenTime`). The person can choose that folder or any folder above it. An album file alone is no proof, because other programs write similar JSON. A folder with no such file is refused with a sentence. When the chosen folder itself holds `.zip`, `.tgz` or `.tar.gz` files, the sentence says to unpack them first. Files outside Google Photos, hidden files and symbolic links are not looked at.

**Parts side by side.** An export in several parts can be unpacked into several folders under the chosen one. Folders at the same path below the folder that holds Google Photos' folders are one folder of the export. A part that holds photos only is found by that folder's name and depth. So a photo can have its JSON, and a folder its album file, in another part. A picture and its video, and an edited copy and its original, are matched within one part only.

**Albums.** A folder is an album when it has an album file: a JSON file that names an album and describes no photo. `metadata.json` is preferred. These are no albums:

- A folder with the name of a year, such as `Photos from 2019`, in the languages the code lists (`YEAR_PREFIXES` in `takeout/album.rs`).
- An album whose title is a date or a year folder's name, or whose description is Google's sentence for automatic uploads.
- An album with no title.
- A folder with no album file.

The title and the date of the album file identify an album, so two folders that agree in both are one album. Descriptions, texts and comments of albums are not imported.

**Edited copies.** A file whose name ends in `-edited`, or the same word in one of the languages of `EDITED`, is left out when its original is in the same folder. The original may have another format. Without its original the copy is imported. The JSON [pairing](takeout-and-time-zones.md#202-how-files-are-matched-to-assets-and-json-to-files) knows only the English `-edited`, so a lone copy in another language can arrive without its original's JSON.

**Live Photos.** A HEIC, HEIF, JPEG, PNG or WebP picture and an MP4, MOV, M4V, MP or `MP~<number>` video with the same name before the extension go together. A video that is `<name>.MP` goes with `<name>.MP.jpg`. There must be exactly one picture and one video, and a video with a JSON file of its own that differs from the picture's stays alone. The importer then decides, as for any import, whether the two are one asset: a long video stays an asset of its own.

**The bin and the archive.** A photo whose JSON says `trashed` is left out, and its Live Photo video with it. fotela has no archive, so an archived photo is imported like the others.

**What the JSON gives.** A description, a place, a favourite, the names of people, and the time the photo was taken, as a moment in UTC. A time equal to the upload time is not used. A time within 24 hours of the upload time gets the tag `date near upload`. It gives no rating and no other tags.

**Notes.** The report says in numbers: files outside Google Photos; folders that are no album because of a day or a year; albums with no title; folders with more than one album file (Google can put two albums of one name into one folder; nothing tells their photos apart, so they become one album); album descriptions and texts; archived photos; photos with no JSON file; JSON files that belong to no photo (a part of the export may be missing); and file names that cannot be read. The first comes from `look`. The others come as `Item::Note` after the last folder.

## In `serve`

`crates/fotela/src/moving.rs` runs `bring` on a thread of its own, one run at a time. It is no job of the job desk: an import can take hours, and a backup, a scan or a new library do not wait for it. It writes in short jobs of the writer thread, batch by batch, as an upload does. All three routes need an administrator.

| Route | Body | Answer |
| --- | --- | --- |
| `GET /api/admin/migrate` | | `sources` (`id`, `service`); `running`; `last` |
| `POST /api/admin/migrate` | `{"source", "folder", "library", "apply", "password"?}` | 202 `{}`; 409 while one runs |
| `POST /api/admin/migrate/stop` | `{}` | 202 `{}`; 409 when nothing runs |

- **Starting.** `folder` is an absolute path; unknown keys are refused. The folder is checked as the command checks it. A folder that is refused, an unknown library and an external one are 400 with a sentence.
- **The password** is asked again, as for a watched folder, because the server reads files outside the data directory (`login::password_again`; a person whom a [sign-in service](outside-sign-in.md) signs in has signed in there again instead). It is not asked for the source, folder and library of the last run: the import after its check, or going on after a stop, also when the server was restarted in between. With login off there is no password to ask, and a run from before the server started does not count, so nobody can have anything moved in.
- **`running`** has `run` (a number by which one run is told from the next), the `source`, `folder`, `library`, `apply`, `started`, `stopping`, `bytes_read` `progress` (`step`, `done`, `total`; 0 while the total is not known), and `resumed: true` when it went on after a restart.
- **`last`** has the same up to `started`, `finished`, `stop_asked`, `free` (bytes free on the disk of the data directory when it ended, left out where the computer is hidden: [fixed settings](fixed-settings.md)), and one of `report`, `refused` (the folder is not the service's export) and `failed`. In the report the lists of names (`notes`, `albums.new`, `files.not_a_photo`, `files.unreadable`) are `{"count", "first"}`, with at most 100 names. `resumed: true` says that the import went on after a restart: its report counts from there, and what came in before counts as already there.
- **Stopping** reaches into a file. The importer gets the source in a wrapper: its reader counts the bytes, and once Stop was asked it breaks off and the source says it is gone. So the file it was at counts as not reached, and one long video does not hold up the stop.
- **When `serve` ends**, an import goes on by itself at the next start (`moving::go_on`), without a person or a password: it was allowed when it began. A check does not; it is quick. `db/moving.json` ([on-disk format](../reference/on-disk-format.md)) holds the import that has begun and how the last run ended. It is written when an import begins and when a run ends, never on the way out, because on a local disk a signal ends the process at once.
  - It holds no place in the export. The run begins at the first photo and compares again, by content, what is in already. That reads those files again and copies none of them.
  - An import does not go on once a person stopped it, or once it ended by itself (through, no room, trouble).
  - When it cannot go on (the folder is away, the library is gone, the operator has fixed the folders), that is how it ended: `failed`, with why, and the page offers to try again. An empty folder counts as that too, and not as `refused`, since a disk that is not mounted looks like one.
  - After three starts in a row where it did not last a minute, it waits for a person, so that an import that ends the server cannot keep it from running.
- **Trouble** with a source, a panic in it included, ends the run and never the writer.

## Adding a source

[Writing an import source](../guides/writing-an-import-source.md) goes through it step by step, along `example.rs`, a source for a service that does not exist; it is not offered. The command, its help and the page take the services from `OFFERED`. `crates/fotela-core/tests/source_kit.rs` runs every source of the list through the real importer, and fails for one without a sample.

## Not done, not verified

- `fotela migrate` and the routes have been run on made-up exports only.
- The importer keeps no digests of what it has read, so a second run, and one that goes on after a restart, reads again the files that the library has.
- A source cannot take options, give faces, or read over HTTP.
- Apart from made-up photos, it has been tried on one real, older Takeout, on macOS, by calling the importer directly: a check of the whole of it, and an import of some of its folders. A real export has not been imported inside `serve`, nor stopped half way.
- A check does not know which videos and pictures fotela does not support (`.mpg`, `.mts` and `.wmv` videos, for example): it counts them as new. The import then lists each one as not imported.
- What the Takeout source expects of an export as Google makes it today (names of JSON files, album files, year folders, edited copies) comes from the code of other tools. It has not been checked on such an export. Favourites, the bin and Live Photos have not been checked on a real export either.
- When one half of a Live Photo cannot be read, the other half is imported alone. Once the missing half can be read, a later run imports it as an asset of its own.
