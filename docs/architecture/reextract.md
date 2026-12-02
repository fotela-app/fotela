---
title: Re-extracting metadata and picture sizes
status: current
last_reviewed: 2026-12-01
applies_to: [crates/fotela-core/src/reextract.rs]
---

# Re-extracting metadata and picture sizes

## 21. Re-extraction and image width and height

`EXTRACTOR_VERSION` is 4 (`fotela-protocol/src/lib.rs`). Newly imported assets are written at the current version. Older sidecars are rewritten by `fotela reextract --library <slug> [--apply]`; without `--apply` it only does a dry run. Version 2 (2026-11-26) added the picture sizes read from the file header (21.1); version 3 added Apple's content identifier (`exif.content_identifier`, see [Merge and Live Photos](merge-and-live-photos.md)); version 4 (2026-12-01) added a video's quarter turn (`exif.rotation`, read from the display matrix; see the on-disk format), so the timeline can lay out a video filmed upright as tall.

### 21.1 What extractor 2 changes

- The width and height of JPEG, PNG, GIF and WebP are read from the file header (`into_dimensions` of `image`, which reads only the header and decodes no pixels). When they differ from the EXIF values, **the file header wins** (decided by the user 2026-11-25: in an edited photo the size in the EXIF may be old). This is the stored size; it is not turned by the orientation.
- The other formats are unchanged: HEIC and AVIF still take the EXIF size (the thumbnail checks the decoder's output against it), DNG is the whole sensor, and video takes the container.
- Extraction runs no external program, so the same file gives the same sidecar on every machine.

### 21.2 The rules of `reextract`

- It touches only sidecars whose `extractor` is lower than the current version. Sidecars written by a newer version are not touched, and merge stubs are skipped. It changes only the `exif` section and the `extractor` field; everything else (unknown keys included) is kept as it is. The original is not touched and the path does not change.
- It first reads the original once and checks its hash. When the hash does not match, it reads no facts from the file (it is listed as FAILED; `verify --full` says more). It also does not rewrite when the result of the type sniffing differs from what the sidecar records.
- **Which fields each version bump may change is fixed in the code** (`may_change` in `reextract.rs`). From version 1, width and height may appear for the first time or change value (never from a value to none); from version 1 or 2, the content identifier may be filled in from nothing; from version 1, 2 or 3, a video's rotation may be filled in from nothing; and nothing else. The report counts each (`rotation_filled` for the last). An asset for which any other field (capture time, orientation, place, and so on) would change **stays on the old version and is listed one by one** (decided by the user 2026-11-25): when the capture time changes the timeline is reordered, and when the orientation changes the thumbnail's key changes, so a person must look first. When anything is listed, the exit code is 1.
- Crash: before the first rewrite it puts down the `.importing` marker that import uses, and removes it only after the index has caught up. If the process dies partway, the next writer re-reads all sidecars when it starts, `serve` refuses to start until then, and `verify` reports an `interrupted-import` warning. Sidecars enter the index only through `fotela_index::put_sidecar`, so the re-read is idempotent, and what people changed in the journal (for example a time that Takeout filled in) is not affected.

### 21.3 Verification

- Automated tests (as of version 2): 3 for extraction (the file headers of the four formats, the file header beating a different EXIF, and keeping the EXIF when the file header cannot be read); 7 for `reextract` (a new import is version 2, a dry run writes nothing, only the width, height and version change and unknown keys are kept, the second run does nothing, the live index equals a rebuild and keeps times changed in the journal, assets whose other facts would change are left, and an original that is damaged is not read); 1 unit test of `may_change`; a crash test that kills the process at four points, after which `verify` reports a warning, `serve` refuses to start, and one more run leaves it clean; 2 command-line tests (the report line of a dry run and exit code 0, and `FAILED` with exit code 1 when an original is damaged).
- Version 4 (2026-12-01): a test that a new import records 270 for `quarters-sideways.mov` and no rotation for the other clips and a photo; one that a version-3 sidecar of that clip gains the rotation and nothing else (taking the rotation and the version out again gives the old bytes back); a unit test of `may_change`; unit tests of reading the matrix (each quarter turn in both versions of the track header; a mirror or a scale is not a turn). On an APFS clone of the acceptance library (the library itself untouched): the dry run listed 917 sidecars to rewrite, 1 video to gain a rotation and nothing held; `--apply` on the clone gave the one portrait iPhone video (stored 1920 × 1080) rotation 90, and `verify` then reported 0 errors and 0 warnings.
- The acceptance library (measured on 2026-11-26, at version 2; run directly on the acceptance library, not on a clone; `meta/` and `index.db` were first backed up in the acceptance folder): the dry run and `--apply` agree; all 918 sidecars were rewritten, 135 gained a width and height, 0 changed value, 0 were left, 0 could not be read, in about 6 seconds. After that, the width and height of 699 still pictures (608 JPEG, 49 GIF, 40 HEIC, 2 WebP) are the same as `sips` gives, picture by picture; in the index, the columns other than width and height, the `blob` table and the `asset_field` table are the same as before, the journal is unchanged, the list of originals (path, size, modification time) is unchanged, and `verify --full` shows zero errors and zero warnings.

### 21.4 Not done

- The HEIC `ispe` box (a HEIC without an EXIF size still has no width and height; all 40 in the acceptance library have one) and AVIF.
