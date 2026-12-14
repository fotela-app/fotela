---
title: Collecting by link
status: current
last_reviewed: 2026-12-14
applies_to: [crates/fotela/src/collect.rs, crates/fotela/src/guest.rs, crates/fotela/src/upload.rs, crates/fotela/src/auth.rs, crates/fotela-core/src/upload/, crates/fotela-core/src/links.rs, crates/fotela-core/src/env.rs, crates/fotela-index/src/apply.rs, crates/fotela-index/src/query.rs, crates/fotela-protocol/src/journal.rs, crates/fotela-protocol/src/links.rs]
superseded_by:
---

# Collecting by link

OpenSpec change `family-and-friends`. A writer of an album makes a collect link; anyone who holds it, with no account, can add photos and videos to the album, and a writer can look at them first. The routes are in [the app contract](../reference/app-contract.md) ("Albums" for a writer's, "Guests" for a guest's); this doc says how they work and why they are safe to leave open.

## What a collect link is

A collect link belongs to one album, and an album has at most one that is not removed (409 when a writer asks for a second). It has:

- **`ends`**: when it stops working, or never. A writer who gives none gets 30 days (`DEFAULT_LIFE_S` in `collect.rs`); an end in the past is refused (400).
- **`on`**: whether it works now (a writer can switch it off and on again).
- **`review`**: whether a guest's files wait for a writer. The default is true.
- **`guests_see`**: whether a guest may look at the album's other files. The default is false.

Its state is in the journal and the index, and its secret is not. The two operations `album.collect` (makes the link, or states its whole state again: every change is a whole record, never a part) and `album.collect_remove` are described in [the on-disk format](../reference/on-disk-format.md) §5.4, and a writer's own actor on them is `user:<account_id>`. The index keeps one row per link ever made (`album_collect`, version 17), removed or not and even when its album is deleted, so that an id never works again: `album.collect` of a removed id, of another album's id, or for an album that does not exist is skipped on replay; making a new link removes the old one; deleting the album removes its links, and an album made later with the same id does not get them back.

The link's **token** is `fc1_` and 64 lower-case hexadecimal characters (32 random bytes). It is in `meta/system/links.json` (kind `collect`, `album_id`, `token`) while the link lives and nowhere else: not in the journal, a log, an error, an address or a thumbnail's path. The page builds the address `<origin>/c#<token>`; a fragment is not sent to the server. Order of writing, inside one `Writer::run` closure (`crate::collect`): making the link puts the token in `links.json` first (`Instance::collect_token_put`), then records `album.collect`, and takes the token out again if the record is refused; removing records `album.collect_remove` first, then erases the token (`collect_token_erase`, which leaves the link in the document with `withdrawn` set and no token). A crash between the token and the record leaves a token for a link the journal never knew: no id of the index has it, so it is answered 404, and the hourly tidy (`links_tidy`) erases it a day after it was made. The tidy also erases the token of a link the index has removed by other means than its route, such as deleting its album (`album.delete`), so that a token never outlives its link. A writer reads the token again with `GET /api/v1/albums/{album_id}/collect`; it is answered only there and when the link is made, with `Cache-Control: no-store`.

A writer sees a link as `{link_id, album_id, ends, on, review, guests_see, changed, files}`, never with the token; `files` is how many files came through it, those in the trash too. Making, changing and removing take the album's library and the writer's level; the generic write route refuses all four collect operations (`album.collect`, `album.collect_remove`, `asset.guest`, `asset.release`), which have routes of their own.

## A guest

A guest is not an account. `POST /c/guest` takes the token in the header `X-Fotela-Link` and a name, finds the link whose token it is, and sets the cookie `fotela_guest`:

- It holds `<link_id>.<secret>`: the link's id and 64 hexadecimal characters the server made for this guest, never the token.
- `HttpOnly`, `SameSite=Strict`, `Path=/c`, `Secure` when the page was reached over https, 30 days.
- The **guest id** is the first 32 hexadecimal characters of the BLAKE3 hash of the secret. The server keeps no record of a guest at all: the guard looks the link up in the index on every request and puts a `Guest` in the request. Asking again makes a new guest, so a guest who loses the cookie cannot reach their earlier files.
- A guest gives a name of 1 to 64 characters, with no control character and none of the marks that turn text around (the bidirectional marks, U+061C, U+200E, U+200F, U+202A to U+202E and U+2066 to U+2069: refused at the HTTP layer, `plain_guest_name` in `guest.rs`; the journal's own rule, `valid_guest_name`, is the same without them and did not change). The name goes into the journal for good, and a writer reads it in the waiting list.

On a guest route (`Needs::CollectLink`, `Needs::CollectUpload`) only the cookie counts: a session or a device token is not looked at, and on every other route a guest is no one. Without the cookie the answer is 401; for a link that does not exist 404, for one switched off 403 `link_off`, for one past its end 403 `link_ended` (see "What a guest can do" below for who is told which). A guest's upload is reached only by the guest of the link who began it, and never by an account.

## What a guest does

`POST /c/uploads` and the routes after it are the upload routes of [uploads](uploads.md), mounted again under `/c/uploads` with `upload::create_as_guest`. Before any byte is stored a guest's file is checked against the link (see "The limits"). When the last byte is there the writer thread imports it as for an account, then records it as the link's doing:

- `asset.guest` (`asset_id`, `album_id`, `link_id`, `guest_id`, `name`, `waiting`), with the actor `link:<link_id>`. `waiting` is the link's `review` at that moment.
- When the link does not review, `album.add` follows in the same group, with the same actor. A guest's file therefore never needs a writer when the link does not review it, and a file that waits is in the album only when a writer lets it in.

A crash between the import and the records is finished by the sweep at start: the asset is there but not the link's, and `adopt_upload` records it, only if the asset was made since the upload began (a file the library already had is never the guest's). A file whose link went off, ended or was removed meanwhile is recorded as waiting, so that it never becomes an ordinary photo of the library; a duplicate of one is answered with the link's code and its bytes are removed (403).

A guest is never told an asset id, and a guest's upload never brings anything back from the trash. Content the library already has is not imported again. If it is in the trash, or waiting, or the link reviews, the answer is `already_there` and nothing at all is recorded; otherwise it is a `duplicate`, and the file is added to the album as the link's. Either answer is 200 and has no asset in it.

A guest reads three things only: `GET /c/mine` (their own files through this link, not in the trash, oldest first, each `waiting` or not), `GET /c/album` (with `guests_see`: the album's files that are not waiting and not in the trash) and `GET /c/t/{asset_id}/{edge}`, a thumbnail of 256 or 1440 pixels of one of their own files or, with `guests_see`, of one the album's list has. The version in those lists is read from the index (`Viewer::guest_version`, from the asset's mime, content hash and orientation), so nothing is decoded to list them. Nothing here serves an original, a detail, a face, a tag or an album's title but the one `POST /c/guest` answers.

## Waiting

A guest's file that a writer has not let in has `waiting = 1` in the index (version 17; columns `waiting`, `guest_link`, `guest_id`, `guest_name` on `asset`). Every read leaves it out: the timeline, the months, collections, albums and their counts, tags, people and their counts, the shared view, the candidates for faces, and the changes feed (which reports it gone until it is let in). On the asset routes (`/api/v1/assets/…`, `/t/`, `/o/`) the guard answers 404 to anyone but a writer of its library or an administrator, so that a reader of the library never learns it. Writers see it in the album's waiting list, `GET /api/v1/albums/{album_id}/waiting`: oldest first, only the album's links', not those in the trash.

- **Let in** (`POST …/waiting/let-in`): one group of `asset.release` for each file and an `album.add` of them, the writer's actor. Only files that wait in this album's links may be named (400 otherwise, for all of them).
- **Leave out** (`…/waiting/leave-out`): `asset.trash`. A file left out is in the trash like any other, but the trash list and its count show it only to writers of the library. Restoring it makes it wait again: restoring clears nothing about `waiting`, so a file a writer left out never reaches the timeline or the album without a writer saying so.

`asset.release` of an asset that is gone is a skipped reference.

## The limits

The defaults are in `Tuning` (`fotela-core/src/env.rs`; tests change them through `FOTELA_DEBUG_TUNING`):

| What | Default | `Tuning` |
|---|---|---|
| Files a link takes, those in the trash and those still being sent included | 500 | `guest_files_per_link` |
| Bytes a link takes | 20 GB (20 x 10^9) | `guest_bytes_per_link` |
| Free space a guest's file must leave | 10 GB, or 5 % of the disk if more | `guest_floor_bytes`, `guest_floor_percent` |
| Uploads of one address being received at once | 4 | `guest_uploads_at_once` |
| Files one address may begin in an hour | 120 | `guest_files_per_hour` |

A guest's upload is refused before any byte is stored (`Viewer::guest_room` and `create_inner` in `upload.rs`): the file name must end in an extension of a type the importer knows (415; `GUEST_EXTENSIONS`); it must say its whole length, by `Content-Length` when it is the whole file or by `Upload-Length` (400 otherwise, so that a `PATCH` cannot grow it); the link must have room for one more file of that length (403, `this link has taken all the files it can` or `…all the bytes it can`); the disk must keep its floor (507); the address must have a place (429 with `Retry-After`). `Fotela-Guest-Name` must come with it (400), percent-encoded UTF-8 under the same rule as the name.

The room is judged from the index (`collect_usage`: files and bytes of the link, the trash included, so a guest cannot refill a link by having a writer empty it) and the staged uploads: those of the link count their whole length, and the bytes that guests of every link have begun and not yet sent are taken off the free space too, so that many started uploads cannot together fill the disk. A staged guest upload that has not moved for `guest_idle_ms` (15 minutes, `Tuning`; `upload::guest_upload_over`) is over: it counts for nothing, a `PATCH` to it answers 404, and the next sweep removes it. Otherwise an upload begun and left would be kept for 7 days ([uploads](uploads.md) §30.6), and one request could hold a link, or the disk's floor, for a week; and an upload left and taken up again later could pass the limits it was judged by when it began, since only its creation is judged.

An address is an IPv4 address as it is, an IPv4-mapped IPv6 address as IPv4, and any other IPv6 address by its first 64 bits, because a household is given a whole /64 and can change within it at will (`guest_address`). The per-address limits and the wrong-link count use that key. The link's files are counted as files, so the two halves of a Live Photo are two; a finished upload still waiting to be imported (for its other half, up to a day) counts whole however long it waits, and only an unfinished one can be over. A request whose body is longer than the length it states is refused (400), and requests that begin uploads are judged one after another, so that none passes the room another has just taken. A guest's own recent staged uploads count toward the link's 500 files, and the 120 an hour are begun uploads, whatever came of them.

## What a guest can do (the security review)

A guest holds one link's token or cookie and nothing else, and the link is the whole credential. A review of it, after it was built, found five things that were changed and recorded the reasons for what was left as it is.

**Fixed.**

1. A guest's upload must state its whole length (400 otherwise), so a `PATCH` cannot grow it past the link's 20 GB or the disk floor.
2. `room()` subtracts what guests of every link have begun and not yet sent from the free space.
3. A staged guest upload idle for more than `guest_idle_ms` (15 minutes) is over: it holds no room, cannot be taken up again (404), and the next sweep removes it, so that one request cannot fill a link or the floor for the 7 days an unfinished upload is kept, nor be resumed past the limits later.
4. The per-address limits and the wrong-link throttle count an IPv6 address by its /64, and an IPv4-mapped one as IPv4.
5. A guest's name may not hold bidirectional marks (refused at the HTTP layer; the journal's rule is unchanged).

**Recorded, and left.**

- The token is checked by hash against every live collect link (`link_token_hash`; the hashes are compared, not the tokens), and a token of the wrong form (`fc1_` and 64 lower-case hexadecimal characters) is dead without any lookup. The time an answer takes therefore tells only whether a token is well formed. That a link is off or ended is told only to the holder of a valid token.
- Between `guest_room` and the creation of the upload's state there is a window, and the link's limits can be overshot by the number of creates that run at once: at most 4 for one /64.
- Wrong links are throttled as wrong passwords are, under the pair of an address and the login `"\0collect"`, which no login name can be, so a guest's wrong guesses never slow a person's login. Every answer that is not "this is a link that works" (404, `link_off`, `link_ended`) counts.
- The cookie holds a link id and a secret, never the token, and the server keeps no state about a guest: nothing about them can leak from a data directory but the guest id and name in the journal.
- Every guest answer is `Cache-Control: no-store`, and thumbnails are `private, no-store`. `/c/t` serves only the guest's own files or, with `guests_see`, the album's files that are neither waiting nor in the trash.
- A collect token is in `links.json` while the link lives and nowhere else.
- A crash between putting the token in `links.json` and recording `album.collect` leaves a token the journal never knew: answered 404, kept for good, harmless.

## What `serve` writes for this

Nothing new in the list of what `serve` writes: the journal through `Writer` (`album.collect`, `album.collect_remove`, `asset.guest`, `asset.release`, and `album.add` and `asset.trash` as for anyone), uploads into the library's staging folder, and `meta/system/links.json` through `Instance::collect_token_put|erase` inside a `Writer::run` closure. No handler touches the index or the journal itself.

## Verification

`crates/fotela-core/tests/collect.rs` (a guest's upload, its record, the sweep after a crash, the room), `crates/fotela/tests/collect_links.rs` (a writer's routes and the guest's), `crates/fotela/tests/crash.rs` (a guest's file imported before the link's record, a guest's Live Photo pair, a second crash while adopting), the unit tests of `guest.rs`, `auth.rs` and `upload.rs`, and `equivalence`, which generates the four operations. The guest's routes are in the table of `serve.rs` and in `what_each_route_needs_is_exactly_this`.
