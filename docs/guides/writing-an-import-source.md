---
title: Writing an import source
status: current
last_reviewed: 2026-12-22
applies_to: [crates/fotela-sources/src/lib.rs, crates/fotela-sources/src/example.rs, crates/fotela-core/tests/source_kit.rs]
---

# Writing an import source

An import source lets people move their library from one more photo service into fotela. You write one Rust module that says which photos an export holds and what the service knows about them. Everything else is there already: copying, finding copies, albums, the check, the report, stopping and going on, the command and the page.

You do not need to know the rest of fotela. This guide follows the example source, "Shoebox" (`crates/fotela-sources/src/example.rs`), a service that does not exist. Every piece of code shown here is in that file, and a test fails when it no longer is. [Importing from another photo service](../architecture/import-sources.md) says how the importer works.

## Before you start

- **Agree in an issue first.** [CONTRIBUTING.md](../../CONTRIBUTING.md) says who can send a pull request, and what it needs.
- **It must be a photo service**, with something to say about its photos: albums, favourites, dates. A folder of photos needs no source. It belongs to a [watched folder](../architecture/watched-folders.md) or an [external library](../architecture/external-libraries.md).
- **A source reads an unpacked folder on the server's disk.** It cannot read a zip file, talk to a server over the network, or take options yet. A service that needs one of these needs an issue about that first.
- **Look at a real export**, best your own. Write down which files it has, how a photo is tied to its details, and what repeats. Do not commit any of it: the sample you add is made up.

## The steps

| Step | Where |
| --- | --- |
| 1. Write the module, with its tests | `crates/fotela-sources/src/<service>.rs` |
| 2. Offer it | `OFFERED` in `crates/fotela-sources/src/lib.rs` |
| 3. Add a made-up export to the test kit | `samples()` in `crates/fotela-core/tests/source_kit.rs` |
| 4. Try it | the command |
| 5. Say how to get the export (if it needs saying) | the page |
| 6. Document it | `docs/` |

## 1. The module

Start with a copy of `example.rs`, and add `pub mod <service>;` to `lib.rs`. The module holds a name and a type that implements `Source`.

### The name

```rust
pub const ABOUT: About = About {
    id: "example",
    service: "Shoebox",
};
```

`service` is what people call the service. `id` is 2 to 32 of `a-z`, `0-9` and `-`; people type it after `--from`. **The id never changes once released.** fotela finds by it what an earlier import recorded, so with another id a second import would bring back what a person has deleted.

### `look`: is this the right folder?

`look` is called once, first. When the folder is not an export of the service, it returns `Stop` with a sentence that says what is missing, followed by `PLAIN_FOLDER`, which says where a folder of photos goes instead:

```rust
            Stop(format!(
                "this folder is not a Shoebox export: there is no shoebox.json in it that can be read. {PLAIN_FOLDER}"
            ))
```

When it is one, `look` returns `Overview`, whose `notes` say what cannot come along:

```rust
        // What fotela has no place for is said before anything is imported.
        let comments = index.get("comments").and_then(Value::as_u64).unwrap_or(0);
        let notes = (comments > 0).then(|| format!("{comments} comments have no place in fotela"));
```

Decide by something only this service writes, not by a file name another program could use.

### `next`: the photos

`next` is called until it returns an empty list. Give a few hundred photos at a time, or one folder. The person can stop between two calls, and sees the count grow. Shoebox has one index file, so `look` fills a queue and `next` empties it:

```rust
    fn next(&mut self) -> Result<Vec<Item>, Stop> {
        let count = self.queue.len().min(BATCH);
        Ok(self.queue.drain(..count).collect())
    }
```

An export with one file per photo should read those files in `next`, not in `look`, because there can be tens of thousands. Give the photos in an order that is the same in every run, so sort what you read from a folder.

An `Item` is one of three things:

- `Photo(Found)`: a photo.
- `More { key, given }`: more about the photo with this key. Use it when the service lists its albums apart from its photos. It can come before or after the photo. One for a photo that never comes is ignored.
- `Note(String)`: a sentence for the person that you only know after reading, for example how many photos had no details.

A `Found` has:

| Field | What to put there |
| --- | --- |
| `key` | Your own id for the photo, unique in the export. A path will do |
| `files` | One file, or a picture and its Live Photo video. fotela checks for itself whether the two belong together |
| `given` | What the service says about the photo |
| `left_out` | `Some(reason)` for a photo that must not come, such as one in the service's bin. It is counted under that reason and not imported, so give the same words each time |

A `FileRef` has an `id` (yours, unique; the path in the export, because the report shows it), the `name` with no folders, and the `size` in bytes. The size must be right: a file that turns out longer or shorter counts as unreadable.

The same photo in two places of the export is two `Found`s with two keys. fotela sees that the bytes are the same, imports one, and puts together what is said in both places.

### `Given`: what the service knows

Say what the export says, and leave out what it does not. Do not look into the photo itself: fotela reads the file's own date and place, and they win over yours. A value that cannot be read counts as absent, and the photo still comes.

| Field | Rule |
| --- | --- |
| `taken` | `When::Local` when the export has the time a clock at the place showed. `When::Moment` (Unix seconds) when it has only the moment; fotela then marks the photo so that the person can set the time zone. Never turn one into the other. Not the time of the upload. `doubt` is a tag that says why the time may be wrong |
| `description` | The person's own words, not what the service made up |
| `place` | From `Gps::rounded(lat, lon, None)`, which refuses impossible values. Many services write 0, 0 for "no place": leave that out |
| `favorite` | `true` turns it on. `false` says nothing |
| `rating` | 1 to 5 |
| `tags` | The person's labels, as they are |
| `albums` | `AlbumRef` with a `key` and the `title`. Two albums with the same key are one album. Use the service's own id if there is one. The key must be the same in the next export, or a second import makes the album again |
| `names` | People in the photo, by name. fotela makes the tag `people/<name>` |

### `open`: the bytes

```rust
        // Without its index the export is gone (a disk unplugged, say): no file after this one
        // would fare better.
        if !self.folder.join(INDEX).is_file() {
            return Err(Trouble::Stop(Stop("the Shoebox export is gone".into())));
        }
        let path = self.resolve(&file.id)?;
        let opened = File::open(path).map_err(|e| Trouble::This(format!("cannot be opened: {e}")))?;
        Ok(Box::new(opened))
```

`open` can be called more than once for one file. It has two ways to fail:

- `Trouble::This`: this one file cannot be had. The import goes on.
- `Trouble::Stop`: nothing more can be had. The import ends, and the person can go on later.

### What a source must not do

- **Write anything**, in the export or anywhere else, or open a connection. `crates/fotela-sources/tests/rules.rs` looks for calls that do.
- **Leave the export's folder.** An export was written by somebody else, and may have been changed since. A path from a file in it can be `../../secret.jpg` or lead through a symbolic link. Copy `resolve` from `example.rs`, and use it for every path that comes out of the export.
- **Panic.** An export can hold anything. Use no `unwrap` and no index on what you read.
- **Bring a new dependency** without a word in the issue. The crate has `serde_json`, `walkdir` and `fotela-protocol`.

### Its tests

Write them at the end of the module, as `example.rs` does, with exports made in a temporary folder. Test at least: a folder that is no export; every value; broken and missing values; a path that leaves the folder; a missing file; a source that has gone away.

```sh
cargo test -p fotela-sources
```

## 2. Offer it

Add an `Entry` to `OFFERED` in `lib.rs`, with your module in place of `takeout`:

```rust
    about: takeout::ABOUT,
    open: |folder| Box::new(takeout::Takeout::new(folder)),
```

The command, its help and the page take the services from this list.

## 3. The test kit

`crates/fotela-core/tests/source_kit.rs` runs every source of the list through the real importer into a real library: twice, cut off half way, with a broken file, checked and imported, with the export compared before and after. A source in `OFFERED` with no sample fails.

Write a function that makes a small export of your service, and add a `Sample` to `samples()`. The comments on `Sample` say what the export must hold. Use only made-up photos: `screenshot(n)` and `photo(n)` give a different picture for each `n`, and `live_video(n)` gives the video that belongs to `photo(n)`.

```sh
cargo test -p fotela-core --test integration source_kit::
```

When a test fails, the message starts with your source's id. Correct the source, not the test.

## 4. Try it

Use a throwaway data directory and a copy of a real export of yours. Without `--apply` nothing is written:

```sh
cargo run -p fotela -- init /tmp/try
cargo run -p fotela -- library create photos --data /tmp/try
cargo run -p fotela -- migrate --from <id> <folder> --library photos --data /tmp/try
cargo run -p fotela -- migrate --from <id> <folder> --library photos --data /tmp/try --apply
```

Compare the numbers of the report with numbers you counted yourself in the export. Every file is in exactly one line of the report. Run the last command again: it must bring nothing new.

## 5. The page

The page offers the service without any change to it. If people need to be told how to get the export, add that to `Start` in `web/src/screens/console/Moving.tsx`, beside what is there for Google, with the sentences in `web/src/i18n/en/moving.ts`. The front end's checks are in [CONTRIBUTING.md](../../CONTRIBUTING.md).

## 6. The docs

- `docs/architecture/import-sources.md`: a section on what your source takes for an export, what it leaves out, and what you have not tried on a real one.
- `docs/guides/running-fotela.md` and the row of `fotela migrate` in `docs/reference/commands.md` name the services.

## Before the pull request

- [ ] It was tried on a real export, and the pull request says from which year, and gives numbers only.
- [ ] No real photo, name or place is in the diff.
- [ ] Every sentence for a person says what happened, and what to do about it.
- [ ] `cargo test -p fotela-sources`, the test kit, and the checks in [CONTRIBUTING.md](../../CONTRIBUTING.md) pass.
