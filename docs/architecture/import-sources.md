---
title: Importing from another photo service
status: current
last_reviewed: 2026-12-21
applies_to: [crates/fotela-sources/src/, crates/fotela-core/src/bring/, crates/fotela-index/src/brought.rs]
---

# Importing from another photo service

fotela has one importer for moving a library in from another photo service with what the service knows about it: albums, favourites, descriptions, dates, places, ratings, tags and names of people. **People cannot use it yet.** No command, route or page runs it, and no service is on the list of sources (`fotela_sources::OFFERED` is empty).

It is not for a folder of photos:

| You have | Use |
| --- | --- |
| A folder that keeps getting photos | [A watched folder](watched-folders.md) |
| A folder that should stay where it is | [An external library](external-libraries.md) |
| A folder to copy in once | [`fotela import`](../reference/commands.md) |
| A library in another photo service | This importer |

`fotela-sources` holds what reads a service. `fotela-core/src/bring/` holds everything that is the same for every service, and `bring` is its entry point.

## A source

A source reads one export and implements the trait `Source` (`fotela-sources/src/lib.rs`):

- `about` gives its id and the service's name. The id never changes, because what the source recorded is found again by it.
- `look` comes first. It says whether the folder is what it should be, and what cannot come along.
- `next` gives the photos, a few hundred at a time. It can also give more about the photo with a given key (`Item::More`), and a sentence for the person about what it found while listing (`Item::Note`), which goes into the report after the notes of `look`.
- `open` gives the bytes of one file.

A source describes and hands over bytes. It is given nothing to write to the library with. `fotela-sources` depends on `fotela-protocol` and on no other crate of fotela, so code in it has no way to call the store, the index or the journal. A test (`crates/fotela-sources/tests/rules.rs`) looks through its text for calls that write a file or open a connection; that finds a mistake, not somebody who hides one, so a new source is still read in review.

A source has two ways to fail. `Trouble::This` says that one file cannot be had. `Stop` says that nothing more can be had.

## A run

`bring(hands, source, slug, apply, go_on)` imports into one library. With `apply` false it is a check: it writes nothing and reports what would come. An external library is refused.

1. **Listing.** It calls `look`, then `next` until the list is empty. A `Stop` here ends the run, and nothing is imported or recorded.
2. **Files**, in batches closed at the same size as an import's ([write order](write-order-and-recovery.md) §6.2). For each file, name and size come first: the content is read and hashed only when the library has a file of that name and size (in a check, also when the source has two). A new file is staged beside the writer (`UploadArea::stage`), and `Instance::import_staged` imports the batch. Before it stages a batch, the run wants room for the batch and 256 MiB more. Where free space is not known (not Unix, so Windows) it does not ask. A file with more or fewer bytes than the source announced counts as unreadable.
3. **Decisions.** It records what the source says, 200 photos at a time, on the photos it just imported and on those the library had already.

The run is not on the writer thread. It asks for the library through `Hands`, one batch at a time: `Hands` is the `Instance` itself in a command, and the `Writer` in a server, so that other writes get in between.

`go_on` is asked before every batch. Trouble with a source or a full disk is a line of the report (`stopped`, `unreadable`), and never an error inside `Writer::run`, because that would stop the writer for good.

A run that ended early is finished by running it again. What it brought stays. What it records depends on why it ended:

- A source that stops while it gives files: the run still records the values of the photos it brought.
- No room, a disk that cannot be written to, or a person's stop, during the files: the run records no values.

`serve` has no importer. When it gets one, the importer is not meant to be a job of the desk. The desk (`console::Jobs`, `crates/fotela/src/console.rs`) runs one long job for the whole server: meanwhile it refuses every other one, the backup included, and the settings changes that hold it. An import of a large library can be expected to take hours (not measured).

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

A check does not read a file that the library has no name and size for, unless the source has another file with both. So it can say more than an import then does:

- A copy that the library has under another name, a purged photo, and a file that is no photo or cannot be read, count as new.
- A date or a place counts as recorded even when the new file turns out to have its own.

## Adding a source

Write a module in `fotela-sources`, and add its line to `OFFERED`. Add its sample to `crates/fotela-core/tests/source_kit.rs`: that test runs every source of the list through the real importer, and fails for one without a sample. `example.rs` reads a service that does not exist and shows how a source is written; it is not offered.

## Not done, not verified

- No source is offered. No command, route or page runs the importer.
- The importer keeps no digests of what it has read, so a second run reads again the files that the library has.
- A source cannot take options, give faces, or read over HTTP.
- It has been tried on made-up photos only.
- When one half of a Live Photo cannot be read, the other half is imported alone. Once the missing half can be read, a later run imports it as an asset of its own.
