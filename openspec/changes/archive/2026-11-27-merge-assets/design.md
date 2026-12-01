# Design

## Context

Design 5.3 and 7.2: stubs, the alias table, and rebuild's handling exist and are tested; nothing writes a stub. P0 pairs a Live Photo only inside one import (one image plus one video of at most 5 s with the same stem). `reextract` shows how to rewrite sidecars crash-safely under a marker and through `put_sidecar`.

Checked against the code on 2026-11-27:

- `fotela_index::put_sidecar` given a stub only upserts the alias row (`fotela-index/src/lib.rs`, the `SidecarFile::Stub` arm). It does not remove the absorbed asset's rows. In a rebuild that is right, because the absorbed asset never had rows; in a live index it is not.
- Index rows carry no sequence number, so what the journal says about the two assets cannot be combined from the rows alone: a favourite is last-write-wins, a tag added on one side may have been removed later on the other, the trash keeps the first date.
- `/o/<asset_id>` and `/t/<asset_id>/<size>` look the id up directly (`fotela_index::primary_blob`); they do not follow aliases.
- `Exif` has no field for Apple's content identifier. `isobmff::quicktime_key` already reads one `mdta` value from a MOV; `nom-exif` hands over the MakerNote as bytes.
- A same-import pair already has a `live_video` blob, so serving a non-primary blob can be built and tested before any merge exists.

## Goals / Non-Goals

**Goals:**

- Live index == rebuilt index across a merge (`equivalence` gains a merge step).
- Every crash point heals.

**Non-Goals:**

- Bursts and RAW+JPEG groups (plan 3.16; a different relation).
- Android Motion Photo (one file with a video inside).
- Un-merging.
- Merging from the web page. `fotela merge` and the pairing repair are command-line actions; `serve` gains no write path.

## Decisions

**1. A merge is an importer action and leaves no journal record** (user, 2026-11-27). The two sidecars are the whole record: the kept one gains the blob, the absorbed one becomes the stub of design 5.3. Rewriting these two existing sidecars is within what 5.3 allows. A journal record would be a new operation (a format addition) and would state the merge twice. A manual `fotela merge` leaves the same trace as the automatic pairing.

**2. Only a picture and its video are merged.** The kept asset's primary is an image and it has no `live_video` blob; the absorbed asset has exactly one blob, a video, and it joins the kept sidecar with role `live_video`. Anything else is refused. The 5-second rule of the import pairing is not applied: a person naming two assets, or two files carrying the same identifier, is better evidence than a duration. No file moves, and the absorbed blob's entry is copied unchanged except for its role.

**3. Kept sidecar first, stub second, under a marker of its own.** Before the first sidecar is rewritten, `meta/<slug>/.merging` is written: `{"v":1,"pairs":[{"kept","kept_key","absorbed","absorbed_key"}]}`. It is removed after the index is right. The marker names the pairs because `.importing` only says "read every sidecar again", and reading the sidecars of a half-done merge (both list the same content) does not finish it. The marker is a transient file like `.importing`, not part of the format of design 11.

**4. Recovery rolls forward.** A writer that finds `.merging` at start finishes every pair it names from the sidecars alone (if the absorbed key still holds an asset sidecar: make sure the kept sidecar has its blob, then write the stub), rebuilds the index, and removes the marker. Finishing is idempotent, so a crash during recovery is the same case again. `verify` reports the marker as a warning (`interrupted-merge`), as it does `.importing`.

**5. The index is rebuilt after a merge, not patched.** Rows change only through `put_sidecar` and `apply_record`, by way of `rebuild_index`. Reason: the exact result (what rebuild gives when it replays every record against the kept asset through the alias) cannot be computed from the rows, see Context. A rebuild is 17.5 s at 100,000 assets plus 100,000 records, a merge is rare, and the pairing repair does all its merges under one marker and one rebuild. `put_sidecar` is not changed; nothing calls it with a stub on a live index.

**6. Which side wins is journal order** (settled by the code, not chosen). After a merge, rebuild replays every record against the kept asset through the alias, so for a field both sides had edited the later record wins, a tag removed after it was added on the other side stays removed, and so on. The absorbed asset's `exif` facts are not carried over: a stub holds none. That is the same as a pair made in one import, whose sidecar has only the picture's facts.

**7. The content identifier is a fact in the sidecar** (user, 2026-11-27): optional `exif.content_identifier`, written by extractor 3. It is additive to sidecar v1 (a new optional key, omitted when absent, last in `exif`); the existing golden bytes do not change and a new golden test pins the key. `reextract` to version 3 may change only this field, and only from nothing to a value; coming from version 1 the version 2 rule (width and height) applies as well. The index keeps it in `asset.content_identifier` (`SCHEMA_VERSION` 2), so pairing reads only the index.

**8. Where the identifier is read.** Images: tag `0x0011` of the Apple MakerNote (EXIF tag `0x927C`). Videos: the `mdta` key `com.apple.quicktime.content.identifier`. A value is kept only if it has the shape of a UUID (36 characters, hex digits and four dashes), so a misread MakerNote cannot produce a pairing. Stored as written; compared without regard to case.

**9. Pairing merges only an unambiguous pair.** Among the assets of a library that are not in the trash and share an identifier: exactly one whose primary is an image and has no `live_video` blob, and exactly one single-blob asset whose primary is a video. Any other group (three assets, two pictures) is listed and left alone. A shared file stem plays no part.

**10. A named blob is asked for with `?role=`.** `GET /o/<asset_id>?role=live_video` serves that blob under the same rules as the primary (ranges, `ETag` from its own content hash, its own name and type). No `role`, or `role=primary`, is the primary as before. An asset without a blob of that role is 404. A query parameter keeps one route and leaves `/o/<asset_id>` as it is; the role names come from the sidecar and are plain strings.

**11. An absorbed id still opens.** The lookup behind `/o/` and `/t/` follows aliases, so an address that named the absorbed asset answers with the kept one.

**12. The page.** The timeline says which assets have a video half (`live_video: true`); opening one shows the picture as before plus a control that plays the video from `/o/<id>?role=live_video` in place, and returns to the picture when it ends or cannot be played.

## Risks / Trade-offs

- The MakerNote layout (header `Apple iOS\0\0\x01MM`, a big-endian IFD, offsets from the start of the MakerNote) is from published descriptions, not yet checked against a real file. The synthetic fixture is built to the same description, so the tests cannot catch a wrong one. The leader checks counts on a clone of the acceptance library (task 2.2), numerically. A wrong layout costs missed pairings, never a wrong sidecar: the UUID shape check rejects anything else.
- A program older than this change that opens a directory with `.merging` in it does not know the marker. It reads both sidecars, reports the shared content as a duplicate, and leaves the merge unfinished until a current program opens the directory.
- A merge on a very large library costs a full rebuild. Accepted (decision 5); `journal-checkpoints` is where rebuild time is dealt with.
