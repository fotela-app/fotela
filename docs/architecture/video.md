---
title: Video thumbnails
status: current
last_reviewed: 2026-12-26
applies_to: [crates/fotela-media/src/video.rs, scripts/build-video-bundle.sh]
---

# Video thumbnails

Video thumbnails are one frame taken by ffmpeg run as a separate program (`fotela-media/src/video.rs`): with `FOTELA_VIDEO_DIR` set, only that folder; otherwise `fotela-video/ffmpeg` beside the executable (after symbolic links), then `ffmpeg` on `PATH`. A candidate is used only after it takes the right frame of `assets/quarters-sideways.mov` (stored sideways, grey for its first half second). The frame is at 1 s (half the length under 2 s, the start when unknown); changing that rule means bumping `THUMB_VERSION`. ffmpeg's rotation is final, as for HEIC; HLG/PQ video and anything that fails give no thumbnail (404, nothing cached) and still play. A video is never copied whole: ffmpeg reads the opened original itself, and of an encrypted one it gets only the parts the picture needs, or the video from its beginning. `FOTELA_TEST_VIDEO` works like `FOTELA_TEST_HEIF`; the synthetic clips and the script that makes them are in `crates/fotela-media/assets/` and `testkit::CLIP_*`.

## 19. Video thumbnails

OpenSpec change `serve-originals-and-video`. In the plan, video thumbnails first relied on "an optional external ffmpeg" (D9), which conflicts with "the user does not need to install anything themselves". The user decided on 2026-11-25 (OpenSpec change `serve-originals-and-video`) to ship with fotela a decode-only LGPL ffmpeg, called as a separate program, the same way as for HEIC.

### 19.1 What was decided

- **Candidates** (`fotela-media/src/video.rs`): when `FOTELA_VIDEO_DIR` is set, only the `ffmpeg` in that folder is used, whether or not it is there (so a test can point at an empty folder to arrange "no decoder", whatever is installed on this machine); when it is not set, first the `fotela-video/ffmpeg` beside the executable, then the `ffmpeg` on `PATH`. The first one that passes the self-check is used for the whole process. HEIC keeps its own candidates; the bundled video ffmpeg is not given to it (it cannot deliver a colour profile).
- **The known clip used for the self-check**, `assets/quarters-sideways.mov` (4 KB): H.264, 3 seconds, stored as 96 × 64 with a display matrix that turns it 90 degrees, so 64 × 96 once upright; the first half second is all grey, then four quadrants of four colours; only one key frame, at the start. The frame at 1 second must have the right size and the right colour in each of the four quadrants. A decoder that does not apply the rotation gives 96 × 64, and one that only jumps to the key frame gives grey; neither is used. Its matrix is `(0, −1, 1, 0)`, so from extractor 4 its sidecar records `exif.rotation` 270 (turned that far clockwise to show it upright); the timeline's proportions (`aspect`, §31.5) swap width and height of a video by this value, never by the EXIF orientation, which a video does not have. It says nothing about HEVC and other codecs: where some decoder is missing, files of that kind get a placeholder tile, which is the right result. All the synthetic clips are made by `assets/make-clips.sh`, see `assets/README.md`.
- **Which frame**: the frame at 1 second; half the length when the duration recorded in the index is under 2 seconds; the start when the duration is not known; when there is no picture at the chosen moment, the start is tried once more. The rule is fixed, and the thumbnail's bytes depend only on the original and `THUMB_VERSION`; changing this rule means adding one to `THUMB_VERSION`. Adding video thumbnails did not bump `THUMB_VERSION`: videos used to be answered 404 without exception, a 404 is never cached, so there was no old cache to invalidate. (It is 3 now, from the DNG tone change in §18.5.)
- **Arguments given to ffmpeg** (not through a shell), when it reads an original in place:
  ```
  -hide_banner -nostdin -nostats -loglevel info -y
  -protocol_whitelist file -ss <seconds, three decimals> -i file:/dev/fd/0
  -map 0:v:0 -an -sn -dn -frames:v 1 -pix_fmt rgb24 -c:v ppm -f image2pipe file:<output>
  ```
  `-ss` before `-i` is exact seeking (it decodes up to that moment, rather than stopping at the nearest key frame). The rotation is left to ffmpeg (its default behaviour), and **the orientation in the sidecar is not applied again**, the same as for HEIC. The result is written as a PPM in a temp folder (the same way `heif.rs` calls ffmpeg), and stderr is written into the same folder. After a 60 second timeout it is killed.
- **A video is never copied whole** (OpenSpec change `video-frame-without-copy`, approved on 2026-12-26; until then it was, once for each thumbnail size, and one over 4 GiB got no thumbnail). The index of an MP4/MOV is often at the end of the file, so ffmpeg has to move about in it. It gets the video in one of three ways (`video::Input`), and the picture is the same in each:
  - **In place**, when the store's reader says that the file on the disk is the original (`BlobRead::plain_file`, `Source::opened`): every library that is not encrypted, and the external ones of an encrypted data directory. ffmpeg gets the opened file as its standard input and reads `file:/dev/fd/0`; nothing above the store learns a path. `pipe:0` would not do: ffmpeg does not seek in it, even when it is a file. On macOS `/dev/fd/0` shares its position with the file fotela opened, so that is set to the start before each run. Windows has no `/dev/fd`: there the input is `fd:`, which ffmpeg has had since version 6. The ffmpeg that comes with fotela is built without it, and none comes with fotela on Windows.
  - **In parts**, an MP4 or MOV of an encrypted library. `isobmff::needed` reads the index and says where the pictures lie from the key frame at the start of what is shown up to 60 pictures after the moment (ffmpeg reads ahead). They are written to a file as long as the original, each at its own place, with the index and holes between them (`scratch::copy_parts`). A track that was cut (an edit list), pictures out of order and places of 64 bits are followed. More than 1 GiB of parts is refused.
  - **From its start**, through a pipe, the other formats (MKV, WebM, AVI, an MP4 in fragments) of an encrypted library, and an MP4 whose index comes first when its parts gave no picture. ffmpeg stops reading when it has the picture. Here `-ss` comes after `-i pipe:0`: before it, ffmpeg gave another picture of an MKV or AVI and none of an MP4 in fragments. An error while the original is read ends the try without a picture.
- **With parts ffmpeg is told to stop at the first error** (`-xerror -err_detect explode`). Without that it makes up what is missing: in 72 tries with the data of one picture missing or cut, 47 gave a wrong picture and exit code 0; with it none did, and 64 gave no picture. `a_picture_whose_data_is_missing_from_the_parts_is_never_a_wrong_one` guards it, and fails without these arguments.
- **What has no thumbnail in an encrypted library and would have one in another**: a damaged or unusual MP4/MOV with its index at the end. HDR and the 60 seconds are final in every way; nothing is tried again.
- **HDR gives no picture**: HLG or PQ video converted without tone mapping is grey and washed out, "either right or nothing". The judgement is based on the line ffmpeg prints on stderr to describe the **input** stream (the `Video:` line contains `arib-std-b67` or `smpte2084`); the output part's line repeats the same marker, so only the lines before `Stream mapping:` / `Output #` are looked at . A synthetic clip marked HLG guards this: if ffmpeg's wording changes, the test fails rather than being skipped. None of the acceptance library's 13 videos is HDR; this was tested only on synthetic samples.
- **The thumbnail carries no colour profile and is not provisional**: it is cached as usual, and `immutable` as usual.
- **A statement at start**: `serve` prints `Video thumbnails are made by ffmpeg (included)` or `... (found on this computer)`, and when none is usable it prints `Video tiles will show a placeholder: ...; videos still play`.
- **Tests say what they exercised**: `FOTELA_TEST_VIDEO` is written the same way as `FOTELA_TEST_HEIF` (`included=works,ffmpeg=works`). A test that depends on a decoder prints which one was used, and prints `NOT TESTED` when there is none; when the variable says `works` but nothing was exercised, the test fails.

### 19.2 The bundled decoder

`scripts/build-video-bundle.sh <output folder>` creates `<output folder>/fotela-video/`: a statically linked `ffmpeg`, `licenses/` (the full text of LGPL-2.1, FFmpeg's `LICENSE.md` and `CREDITS`), and `MANIFEST.txt` (the source address, sha256, configure arguments, patent notice). The source is the FFmpeg release package named in the script (`FFMPEG=9.1`), sha256 `1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433` (recorded when it was downloaded on 2026-11-25). The configure line:

```
--disable-everything --disable-autodetect --disable-network --disable-doc
--disable-debug --disable-shared --enable-static --disable-programs --enable-ffmpeg
--disable-avdevice --disable-swresample --enable-avformat --enable-avcodec --enable-avfilter --enable-swscale
--enable-protocol=file,pipe --enable-demuxer=mov,matroska,avi
--enable-decoder=h264,hevc,mjpeg,mpeg4,h263,vp8,vp9
--enable-parser=h264,hevc,mjpeg,mpeg4video,h263,vp8,vp9 --enable-bsf=vp9_superframe_split
--enable-filter=buffer,buffersink,format,null,scale,trim,setpts,transpose,hflip,vflip,rotate
--enable-encoder=ppm --enable-muxer=image2pipe
```

There is no `--enable-gpl`, `--enable-version3` or `--enable-nonfree`; the script checks that the licence configure reports is "LGPL version 2.1 or later", and fails if it is not. At the end the script checks that the executable depends only on the system's C runtime (on macOS, also the three system frameworks CoreFoundation, CoreVideo and CoreMedia that libavutil links unconditionally, which every Mac has), and checks that `ffmpeg -protocols` lists only `file` and `pipe`. The whole executable is LGPL-2.1-or-later, and its relation to fotela is only "one program starts another"; no part of it is linked into fotela. H.264, HEVC, MPEG-4 Part 2 and H.263 have patent issues in some countries, and the manifest says so. AV1 is not included: ffmpeg's own AV1 decoder needs hardware.

| Build | Result |
|---|---|
| macOS 27 (arm64) | 32 seconds; `ffmpeg` 6.4 MB; copied to another folder it still passes the self-check, and synthetic clips of six codecs are all decoded right |
| Linux (arm64 container, Debian 13) | `ffmpeg` 7.3 MB, depends only on `libc.so.6` and `libm.so.6`; all tests pass with it; in a `debian:trixie-slim` with nothing installed, with `fotela` and `fotela-video/` placed together, `serve` says `ffmpeg (included)` and the video tile is a JPEG |
| Debian 13's own ffmpeg 7.1 | passes the self-check, all six codecs decoded right (unlike HEIC) |

### 19.3 Verification

- The tests passed on macOS with the bundled decoder and with Homebrew's ffmpeg 9.1, and in the Linux container with the bundled one.
- The acceptance library's 13 videos (11 H.264, 2 HEVC; MOV 6, 3GP 6, MP4 1): all 26 thumbnails are JPEG and none carries an ICC profile; the two HEVC videos with a -90 degree rotation come out upright; making the 256 size first, the smallest (1.0 MB) took 0.05 seconds and the largest (166 MB) 0.24 seconds (copy included; the temp folder's use is one copy of the original). By these numbers, "take one frame, produce two sizes" (the next step of design decision 8) is not needed now.
- The SSIM of the frame taken at the same moment with this machine's ffmpeg 9.1, compared with the 1440 size: lowest 0.907, median 0.979, and 2 of the 13 are below the plan's 0.95. The lowest one (1 second long, 1080p, very detailed) scores 0.907 against the frame at 0.5 seconds and only about 0.67 against every other moment before and after, which shows the frame taken is the right one; the same frame compared between two scaling methods also scores only 0.68, so the difference comes from scaling and JPEG compression, not from taking the wrong frame. So for clips like this 0.95 is not a reliable criterion; the criterion should be "the requested moment scores highest".
- Afterwards the acceptance library's `originals/`, `meta/` and `index.db` had not changed, and `derived/` had only these 26 more.
- **The three ways of reading** (2026-12-26): 12 made videos of 10 to 73 MB (H.264, HEVC, MPEG-4, Motion JPEG and VP9 in MP4, MOV and MKV; 10 to 240 pictures a second; cut, with key frames 8 seconds apart, with pictures that refer across a key frame), at three moments each, gave the same pixels in place as without a readable file, also with four such runs at once. A made 4K video of 12.1 GB took 0.5 seconds in place, where a copy alone took 9.6 seconds. With 3 pictures read ahead in place of 60, 11 of the 36 gave no picture and none a wrong one. Real videos were not tried.
- **Little memory** (2026-12-26): an encrypted library in a Linux container with 64 MB of `/dev/shm`, with Debian's ffmpeg. A MOV and an MKV of 221 MB each (1080p) and a 4K HEVC video of 95 MB (50 Mbit/s) got both thumbnail sizes, asked for one at a time, in 0.7 to 2.9 seconds with a debug build. At most 52 MB were in use, and nothing was left there.

### 19.4 What was not done

- Transcoding (what a browser cannot play it cannot play), HDR tone mapping, AV1, import of MTS/MPG/WMV, hover preview and animated thumbnails, pre-generation.
- A Windows decoder bundle and a macOS x86_64 bundle (the release workflow builds `linux-x86_64`, `linux-arm64` and `macos-arm64` with `scripts/build-video-bundle.sh`; the macOS archives are ad-hoc signed only), the same as for HEIC. CI has no video decoder, so the video thumbnail tests there prove nothing; the tests of `/o/`, ranges and the page need no external program and run on all three platforms.
- Nobody has looked at the thumbnail pictures of real videos, and playback has not been tried in Safari.
- What is written to the temp folder during decoding is plaintext: the parts of an encrypted library's video, and the picture ffmpeg makes. For an encrypted data directory that folder is in memory on Linux, and a video whose parts and picture do not fit there gets a placeholder; on macOS it is on the disk ([the encrypted mode](encrypted-mode.md)). The parts are about three seconds of the video (30 MB of a made 4K video with 60 Mbit/s), a 4K picture is 25 MB, and up to 8 are decoded at once.
- **Reading in place on Windows was not tried with a real ffmpeg**: only the arguments are tested there. On macOS `fd:` gave the same picture with ffmpeg 9.1.
