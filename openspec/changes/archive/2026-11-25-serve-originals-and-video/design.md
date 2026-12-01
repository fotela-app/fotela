# Design

## Context

See proposal.md for why and for the measurements. What is there today:

- `serve.rs`: every handler runs a closure on a blocking thread through `blocking()` and returns a whole value. The thumbnail route holds a `decoders` permit while it works. The `guard` middleware checks `Host` and sets one content security policy on every answer; it has no `media-src`, so a `<video>` is blocked today.
- `Viewer` owns the store and a read-only index connection behind a mutex. `BlobStore::open` returns a `BlobRead` (`Read + Seek + Send`); nothing above the store sees a path.
- `index::primary_blob` returns library, hash, locator, mime, size, orientation and dimensions of the primary file of an asset that is not in the trash. The original name and duration are in the index (the timeline shows them) but not in this struct.
- `heif.rs` is the model for an external decoder: candidates in order, a known-picture check once per process, a temp folder for the input, a 60 s limit, stderr captured, a `FOTELA_TEST_HEIF` variable so tests state what must have been exercised.
- axum is built with `http1`, `json`, `query`, `tokio` only; tokio with `rt-multi-thread`, `net`, `sync`. `futures-util` and `http-body-util` are in `Cargo.lock` through axum but are not direct dependencies.
- The page (`app.js`) fills the viewer's stage with an `<img>` of the 1440 thumbnail or a placeholder box.

## Goals / Non-Goals

**Goals:**

- The route and the player work, and are proved by tests, with no external program at all, so CI covers them on all three platforms.
- A download cannot starve thumbnails, and cannot make the server hold a file in memory.
- The video decoder obeys the rules the HEIC decoder set: ships with fotela, checked before use, wrong means absent.

**Non-Goals:**

- A general static-file or range library. One route, single ranges.
- Sharing code between the HEIC and video decoder modules beyond what is trivially common.

## Decisions

**1. `/o/<asset_id>` serves the primary file through the store.**
`Viewer` gains one method that looks the asset up (index mutex held only for the lookup) and returns the opened reader with length, mime, content hash and original name. `primary_blob` is extended to return the name and the duration (decision 9 needs it). The handler never sees a locator or a path. Rejected: addressing by content hash (the page has asset ids; a hash in the URL adds nothing while there are no accounts).

**2. Ranges are parsed by hand: one range, three forms.**
`bytes=a-b`, `bytes=a-`, `bytes=-n`, clamped to the length; start at or past the end is 416; anything else in the header (several ranges, another unit, garbage) is ignored and the whole file sent, which RFC 9110 allows. A zero-length file answers 200 with an empty body and a suffix range on it is 416. This is about forty lines with a table-driven unit test; a crate for it would be a new dependency for less.

**3. The body is streamed in chunks read on blocking threads.**
The handler seeks to the start of the range on a blocking thread and returns a body that yields chunks of 256 KiB, each read by `spawn_blocking`, until the range is exhausted. At most one chunk per request is in memory; a client that goes away drops the body and the file is closed. No `decoders` permit is taken: that semaphore bounds decoding, and a paused video would otherwise hold a permit for minutes.
The stream is built with `axum::body::Body::from_stream` over a `futures_util::stream::unfold`; `futures-util` (MIT OR Apache-2.0, already in `Cargo.lock` through axum) becomes a direct dependency of `fotela` with default features off and `std` on, and no crate is added to the lock file (decided 2026-11-25: one line of dependency against hand-writing `http_body::Body`'s poll machinery). Rejected: `tower-http`'s file service (needs a path, which the layers above the store do not have) and `tokio::fs` (same, and a new tokio feature).

**4. Headers.**
`Content-Type`: the mime recorded at import (decided by content, never by the source file's extension). `X-Content-Type-Options: nosniff` is already set by `guard`. `ETag`: the content hash, quoted, strong. `Cache-Control: private, no-cache`: the browser may keep it but asks each time, and gets a 304; an asset can be trashed between runs, so "forever" would be wrong here although the bytes behind an id never change. `Content-Disposition: inline` with `filename*=UTF-8''…` (percent-encoded original name) and no plain `filename` fallback beyond an ASCII-safe one; the page's link uses the `download` attribute, so one address both shows and saves. HEAD comes for free from axum's GET routing; a test states it.

**5. The policy gains `media-src 'self'` and nothing else.**
Originals are answered under the same policy as everything else (`default-src 'none'` and the rest), so an original that a browser decides to render as a document can run nothing.

**6. The page.**
For a video the stage gets `<video controls preload="metadata" playsinline>` with `src="/o/<id>"` and the 1440 thumbnail as `poster` when the item has one. On the element's `error` event it is replaced by the poster image or the placeholder, one sentence, and the link. When the stage is emptied (step, close) the video is paused, its `src` removed and `load()` called, which is what ends the request. Every asset's caption gets an "Original" link (`href="/o/<id>"`, `download` set to the item's name). Pictures keep showing the thumbnail: an original HEIC or DNG would not render, and a 12-megapixel JPEG per step is not what the viewer is for. No `canPlayType` guessing up front: containers lie and the `error` event is the truth.

**7. Video frames come from ffmpeg, as a separate program.**
A new module in `fotela-media`, shaped like `heif.rs`. Candidates: when `FOTELA_VIDEO_DIR` is set, `ffmpeg` in that folder and nothing else; otherwise `ffmpeg` in `fotela-video/` next to the executable, then `ffmpeg` on `PATH`. The first to pass the check (decision 10) is used for the life of the process. A set variable excludes the rest so that a test of the real binary can arrange "no decoder" by naming an empty folder, whatever is installed on the machine. The check is a method on a candidate; tests that compare candidates (bundled, installed, stand-ins) build them directly and do not go through the remembered choice. The HEIC module keeps its own candidates; the bundled video ffmpeg is not offered to it.

**8. The original is copied to a temp folder for the decoder.**
MP4 and MOV often keep their index at the end and ffmpeg must seek, so a pipe will not do, and the store gives no path. Same as HEIC, at a higher price: the 166 MB acceptance file is copied once per size on first view. Accepted for now and measured in task 5.3. If it hurts, the next step is to take the frame once and write both sizes from it; that changes `Viewer::thumbnail`'s shape and is not done before the numbers say so. Rejected: letting ffmpeg read `http://127.0.0.1/o/…` (needs network protocols in the decoder, the opposite of what decision 11 wants); a store method that lends out a path (breaks the rule that upper layers see none).
The 60 s limit covers the decoder run, not the copy. A copy that fails (disk full) is a failed thumbnail: 404, nothing cached.
A video whose recorded size is over 4 GiB (`video::MAX_INPUT = 4 << 30`) gets no thumbnail and is not copied: `video::frame` measures the reader and refuses it before copying or starting anything, so `Viewer::thumbnail` answers `None`, the tile is a placeholder, nothing is cached, and the video still plays and downloads (user, 2026-11-25). With up to 8 decodes at once this bounds the temp folder to about 32 GiB in the worst case, and in practice to the few videos on one screen.

**9. Which frame.**
At one second; for a video the index says is shorter than two seconds, at half its duration; at zero when the duration is unknown. If no frame comes back, once more at zero. One second because first frames are often black or a fade; a fixed rule because a thumbnail's bytes may depend only on the original and `THUMB_VERSION`. Seeking is done by ffmpeg's accurate input seek, so the frame is the one displayed at that time, not the nearest keyframe. If this rule ever changes, `THUMB_VERSION` goes up.

**10. The known clip.**
A synthetic clip under `assets/`, a few KB: H.264 in MOV, stored on its side with rotation metadata, four quarters in four colours, the colours changed after the first half second, three seconds long. The check asks for the frame at one second and compares size, uprightness and the four colours. It catches a decoder that ignores rotation, cannot seek, or returns garbage. It is made with the locally installed ffmpeg and libx264 from generated pixels; the command is written next to it. It says nothing about HEVC or the other codecs: a decoder that passes and lacks a codec fails on that file and the file shows a placeholder, which is the right outcome.

**11. What ffmpeg is told.**
No shell. `-nostdin`, input restricted to local files (`-protocol_whitelist file` before the input), first video stream only, one frame, no audio or subtitles, output as a PPM file in the same temporary folder as the input (the way `heif.rs` drives ffmpeg; chosen 2026-11-25 over stdout, which would need a reader thread for no gain), stderr to a file in that folder, rotation applied by ffmpeg (its default). The argument list as built (task 3.2):

```
-hide_banner -nostdin -nostats -loglevel info -y
-protocol_whitelist file -ss <seconds, 3 decimals> -i file:<input>
-map 0:v:0 -an -sn -dn -frames:v 1 -pix_fmt rgb24 -c:v ppm -f image2pipe file:<output>
```

`-loglevel info` is needed because the HDR check (decision 12) reads the input's stream line, which ffmpeg prints only at that level. The PPM is decoded with the `pnm` decoder already enabled, under the existing size and memory limits, and goes through `finish()` with no orientation. The exact arguments are fixed in task 3.2 against both the bundled build and ffmpeg 9.1, and written into design.md then.

**12. HDR is refused by asking the decoder what it sees.**
Phones since about 2020 record HLG by default in some modes; converted naively the frame is grey and flat, and "right or absent" forbids showing it. ffmpeg's own description of the input (its `Stream … Video:` line on stderr) names the transfer; when it is `arib-std-b67` or `smpte2084` the frame is discarded. Rejected: reading `colr` from the sample entry ourselves (more parsing of untrusted input; and ffmpeg also knows what the bitstream says when the container is silent). The risk that the line's wording changes between versions is covered by a test with a tagged synthetic clip that fails loudly.
None of the 13 acceptance videos is HDR, so this path is tested on synthetic input only.

**13. The bundle.**
`scripts/build-video-bundle.sh <output-dir>` builds `fotela-video/` from a pinned ffmpeg release (checksum recorded at download, as for libheif): `ffmpeg` (one executable, its libraries inside it), `licenses/`, `MANIFEST.txt`. Configure starts from `--disable-everything --disable-autodetect --disable-network --disable-doc` and no `--enable-gpl`, `--enable-nonfree` or `--enable-version3`, then enables only:

- demuxers: mov (also MP4, M4V, 3GP), matroska (also WebM), avi;
- decoders, each for a reason: h264 and hevc (acceptance library), mjpeg and mpeg4 (the Takeout's AVIs), h263 (old 3GP), vp8 and vp9 (WebM is an imported type); with their parsers and bitstream filters;
- the `file` and `pipe` protocols; the PPM encoder and the image pipe muxer; the scaler; the filters rotation needs.

The script ends, like the HEIC one, by listing what the executable links and failing on anything beyond the system's C runtime. The whole executable is LGPL-2.1-or-later; it ships with the licence text, the source address and checksum, and the script itself is the means to rebuild or replace it. The manifest carries the patent note. The exact flag list is verified in task 4.1, because flag names differ between ffmpeg releases.
AV1 is left out: ffmpeg's own AV1 decoder needs hardware. An AV1 file shows a placeholder.

**14. Tests say what they exercised.**
`FOTELA_TEST_VIDEO`, with the same grammar as `FOTELA_TEST_HEIF` (`included=works,ffmpeg=works`). Video thumbnail tests print the decoder used, print `NOT TESTED` when there is none, and fail when the variable names something that was not exercised. Everything about the route, ranges, headers and the page needs no decoder and has no such escape.

## Risks / Trade-offs

- [A multi-gigabyte video is copied whole to take one frame, twice] → Measured in 5.3; decision 8 names the next step. The copy lands in the system temp folder and is removed when the call returns.
- [Browsers differ in what they play: HEVC, MOV and 3GP are not universal, AVI plays nowhere] → The page falls back on the `error` event. Task 2.4 records what Chrome and Safari on this machine play of the synthetic clips; nothing is promised beyond the fallback.
- [The plaintext temp copy matters for the encrypted mode] → Same as HEIC; P5's "plaintext hygiene" list gets this entry in the docs.
- [The bundled ffmpeg is only ever built on macOS arm64 and Linux arm64 here] → As for HEIC; said in the docs. Windows waits for P7.
- [CI proves nothing about video thumbnails] → Said in the proposal and the docs; the local runs and the Linux container are the evidence.
- [A `no-cache` original is revalidated on every view] → One cheap request; a video already playing is not interrupted by it.
- [Range requests on a 166 MB file each seek and read on blocking threads] → Bounded by tokio's blocking pool; one chunk at a time per request.
- [ffmpeg on `PATH` is a stranger's program] → It runs only when the bundle is absent, only after the known-clip check, with local-file input only.

## Open Questions

None. The bundle pins ffmpeg 9.1, the version measured on this machine, unless a newer stable release exists when task 4.1 is done; it changes no spec. The user confirmed on 2026-11-25 (in the session that started building this change) that the decode-only LGPL ffmpeg ships with fotela, that this branch stacks on `add-dng-thumbnails`, and the 4 GiB limit of decision 8.
