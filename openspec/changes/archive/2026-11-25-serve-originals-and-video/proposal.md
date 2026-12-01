# Proposal

## Why

The timeline can show a picture at 1440 pixels and nothing more: there is no way to get at the file itself, a video is a grey tile that cannot be played, and "what is in my library" stops short of the thing the library exists to keep. HANDOFF.md ranks this fourth among the next steps (design.md section 16 lists both under "没做的"). The acceptance library has 13 videos and the user's Takeout about 300 of the kinds fotela imports.

## What Changes

- **A route for the original.** `GET /o/<asset_id>` answers with the bytes of the asset's primary file exactly as stored, with byte-range support, so a browser can seek in a video and resume a download. It is streamed, never held in memory: the largest acceptance video is 166 MB.
- **Videos play in the viewer.** A video asset opens in a player fed by that route. fotela does not transcode: what the browser cannot play shows its still frame (or the placeholder), says so, and offers the file.
- **Every asset offers its original** from the viewer, as a link to the same route.
- **Video thumbnails.** A video gets a thumbnail at both sizes, a frame taken one second in (design decision 9), upright.
- **The frame is taken by a decoder that ships with fotela** (user, 2026-11-25): a decode-only ffmpeg built by a script into a `fotela-video/` folder next to the executable and run as a separate program, the way the HEIC decoder is. An `ffmpeg` found on the computer is only a fallback for builds without the folder. Either is used only after it extracts the right frame from a known clip. This replaces the plan's "ffmpeg is an optional external dependency" (D9), which conflicted with "users install nothing".
- **A video whose picture would come out wrong gets no thumbnail.** HDR video (HLG or PQ) needs tone mapping that is not built; such a file keeps its placeholder and still plays.
- `THUMB_VERSION` stays at 2. Video answered 404 until now and a 404 is never cached.

Measured on 2026-11-25. Acceptance library, 13 videos: 11 H.264 and 2 HEVC, all 8-bit, in MOV (6), 3GP (6) and MP4 (1); the two HEVC files carry a -90 degree rotation; 1.0 s to 69.6 s long; 1.0 MB to 166 MB. The Takeout (file names only, read-only): 238 mp4, 32 avi, 15 3gp, 10 mov, 1 m4v, plus 23 mts, 11 mpg and 2 wmv; the 32 AVIs are Motion JPEG (27) and MPEG-4 Part 2 (5).

Out of scope:

- Transcoding of any kind: no re-encoding of video for browsers, no full-size JPEG of a HEIC or DNG. The original is served as it is.
- Importing MTS, MPG or WMV. They are not recognised today and stay that way.
- The video half of a Live Photo. The route serves the primary file only.
- Tone mapping of HDR video; colour-managing video frames beyond what the decoder does for 8-bit video.
- Hover previews, scrubbing strips, animated thumbnails, pre-generating thumbnails.
- A Windows build of the decoder folder, x86_64 builds, signing: P7, as for HEIC.
- Using the bundled ffmpeg for HEIC. It cannot hand over a colour profile; `heif-dec` stays the HEIC decoder.
- Accounts. The route is as open as the rest of `serve`: loopback only, `Host` checked.

Nothing in design.md section 11 is touched: no sidecar, journal, naming or locator change. `serve` stays read-only: it reads originals through the store and writes only thumbnails under `derived/`. Code above the store still sees no path inside the data directory; the video decoder needs a seekable file, so the original is copied to a temporary folder first, as HEIC does.

Licences: no new Rust dependency is intended (design decision 3). The bundled ffmpeg is LGPL-2.1-or-later, built without GPL or non-free parts, and is a separate program that fotela starts; nothing of it is linked into fotela. The user chose this on 2026-11-25. H.264, HEVC and MPEG-4 decoding carry patent questions of the kind already noted for HEVC in the HEIC bundle; the bundle's manifest says so.

This change is written to be applied after `add-dng-thumbnails`. It does not need it, but both add a decode path to `thumb.rs` and a line to `serve`'s start-up output.

## Capabilities

### New Capabilities

- `originals`: serving an asset's original file over HTTP: exact bytes, ranges, headers, what is refused, and that serving changes nothing.
- `viewer-page`: what the web page does when one asset is opened: playing a video, falling back when the browser cannot, offering the original.

### Modified Capabilities

- `thumbnails`: adds what a thumbnail of a video is (which frame, upright, made by the decoder that ships with fotela, absent for HDR and when no decoder is usable). No existing requirement changes.

## Impact

- `crates/fotela/src/serve.rs`: the `/o/{asset_id}` route, range parsing, a streamed body, `media-src 'self'` in the content security policy.
- `crates/fotela-core/src/instance.rs` (found while building, 2026-11-25; committed on `add-dng-thumbnails`, whose CI on macOS failed the same way): taking the data directory's lock waits up to 250 ms before saying "in use". The new tests made `tests/view.rs` fail with a spurious "in use" in 16 of 20 runs (1 of 15 on the base branch); most likely a child process being started by another thread briefly holds a copy of the lock's descriptor. With the wait: 0 of 20. A second writer is still refused, a quarter of a second later.
- `crates/fotela-core/src/view.rs`: `Viewer` hands out a reader, length, type, hash and name for an asset's primary file; the video decoder's description for the start-up line.
- `crates/fotela-index/src/query.rs`: the original name and duration join what `primary_blob` returns (a query, not a schema change).
- `crates/fotela-media`: a new module that finds, checks and runs the video decoder; `thumb.rs` gains a decode path; synthetic clips under `assets/`.
- `crates/fotela/src/web/`: player, fallback and "original" link in `app.js`, `app.css`, `index.html`.
- `scripts/build-video-bundle.sh`: new. Its output lands under the git-ignored `target/`.
- `Cargo.toml`: possibly a direct dependency on a crate already in `Cargo.lock` for the streamed body; no crate new to the lock file.
- `derived/`: two thumbnails per video on first view. Temporary disk use while a frame is taken: one copy of the video.
- Docs: `docs/design.md` (section 16, a new section), `HANDOFF.md`, `photo-library-plan.md` (D9, 3.10, 3.16), `CLAUDE.md` (routes, the video folder, the test variable).
- CI has no video decoder: the video thumbnail tests prove nothing there. The route, range and page tests need no external program and run on all three platforms.
