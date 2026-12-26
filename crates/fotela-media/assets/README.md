# Files built into the program

`tiled-rotated.heic` (2.6 KB) is the picture an external HEIC decoder has to
get right before fotela uses it (`src/heif.rs`). It is synthetic: four flat
colours, 1100 x 700 as stored, encoded by macOS in twelve 512 x 512 tiles and
marked to be shown turned a quarter clockwise. Upright it is 700 x 1100 with
blue top left, red top right, yellow bottom left and green bottom right.

Made on macOS 27.2.1 with ffmpeg 9.1 and `sips`:

```sh
ffmpeg -f lavfi -i color=c=0xE01010:s=550x350 -f lavfi -i color=c=0x10C010:s=550x350 \
       -f lavfi -i color=c=0x1010E0:s=550x350 -f lavfi -i color=c=0xE0E010:s=550x350 \
       -filter_complex "[0][1][2][3]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0" \
       -frames:v 1 -q:v 2 quad.jpg
# insert an EXIF APP1 segment with Orientation = 6 after the first two bytes
sips -s format heic -s formatOptions 60 quad_o6.jpg --out tiled-rotated.heic
```

The file carries the turn twice, as an iPhone photo does: as a rotation
property in its structure, which decoders obey, and as EXIF orientation 6,
which fotela records in the sidecar and must not apply on top.

`display-p3.heic` (1.2 KB) is a picture with a colour profile, for the tests
that check a thumbnail keeps it. It is synthetic: 128 x 48, orange on the
left and blue on the right, in one tile, not turned, with the Display P3
profile of macOS embedded (536 bytes). `heif-dec` writes that profile into
its JPEG unchanged. `tiled-rotated.heic` above has no profile.

Made on macOS 27.2.1 with ffmpeg 9.1 and `sips`:

```sh
ffmpeg -f lavfi -i color=c=0xE08010:s=64x48 -f lavfi -i color=c=0x1080E0:s=64x48 \
       -filter_complex "[0][1]hstack" -frames:v 1 halves.png
sips --embedProfile "/System/Library/ColorSync/Profiles/Display P3.icc" halves.png --out halves-p3.png
sips -s format heic -s formatOptions 60 halves-p3.png --out display-p3.heic
```

`quarters.dng` (26 KB) is the picture the RAW helper `fotela-raw` has to
develop correctly before fotela uses it (`src/raw.rs`). It is synthetic and
shaped like the phone DNGs it stands in for: uncompressed 16-bit Bayer data
(RGGB) in one TIFF directory, no preview, a 136 x 96 sensor with a default
crop of 120 x 80, and a colour matrix that makes the camera's colours linear
sRGB. Developed, it is 120 x 80 with blue top left, red top right, yellow
bottom left and green bottom right, not turned. It is exactly what
`testkit::raw_dng(&JpegSpec::default())` builds, and the test
`the_checked_in_dng_is_what_the_test_kit_builds` holds the two equal. To
remake it after changing the builder, write that function's output over
this file, for example from a throwaway test:

```rust
std::fs::write("crates/fotela-media/assets/quarters.dng",
               fotela_media::testkit::raw_dng(&Default::default())).unwrap();
```

## Video clips

All synthetic, a few KB each, made by `make-clips.sh` in this folder (macOS
27.2.1, Homebrew's ffmpeg 9.1 with libx264, libx265 and libvpx). The script
is deterministic: run twice, it writes the same bytes. `src/testkit.rs`
describes each clip (`CLIP_*`) for tests in any crate.

Most are "quarters" clips: grey (128, 128, 128) for the first half second,
then blue top left, red top right, yellow bottom left and green bottom right,
the colours of the HEIC and DNG pictures above.

| File | What it is | For |
|---|---|---|
| `quarters-sideways.mov` | H.264 in MOV, 3 s, stored 96 x 64 turned a quarter clockwise, display matrix 90 degrees; upright 64 x 96. One keyframe, at 0 s | The clip a video decoder must get right before it is used: at 1 s, upright, four colours. A decoder that ignores rotation returns 96 x 64; one that seeks only to keyframes returns grey |
| `quarters-sideways-front.mov` | The same with its index in front | The same, read from its beginning through a pipe |
| `trimmed.mp4` | H.264 with AAC in MP4, 64 x 48, 5 s of ffmpeg's `testsrc2` of which the first 1.3 s were cut off without encoding again: an edit list, pictures out of order, a key frame every 24 | A picture taken from only the parts of a file it needs |
| `leading.mov` | HEVC in MOV, 64 x 48, 3 s of `testsrc2`, a key frame every 24. Pictures shown before a key frame need the ones before it and are marked as if they did not, as an iPhone does | A picture after a later key frame, taken from only the parts of a file it needs |
| `fragments.mp4` | The same 5 s, not cut, without sound, in fragments | A picture taken from a file read from its beginning |
| `one-second.mp4` | H.264 in MP4, 1 s, 64 x 48: orange from 0.25 s to 0.75 s, grey before and after | The frame at half the length of a short clip |
| `hlg.mp4` | H.264 in MP4, 2 s of quarters, 64 x 48, tagged BT.2020 / ARIB STD-B67 (HLG) | HDR refusal |
| `hevc.mp4` | HEVC (`hvc1`) in MP4, 3 s of quarters, 64 x 48 | One per codec |
| `mjpeg.avi` | Motion JPEG in AVI, 3 s of quarters, 64 x 48. Import reads no duration from AVI | One per codec |
| `mpeg4.avi` | MPEG-4 Part 2 in AVI, 3 s of quarters, 64 x 48. Import reads no duration from AVI | One per codec |
| `h263.3gp` | H.263 in 3GP, 3 s of quarters, 128 x 96 (a size H.263 allows) | One per codec |
| `vp9.webm` | VP9 in WebM, 3 s of quarters, 64 x 48 | One per codec |

The HLG tag has to be set inside the filter graph (`setparams`): ffmpeg 9.1
takes the colour description of the frames over `-color_trc` and friends on
the command line, and the clip silently comes out untagged otherwise.

`faces/` holds four public-domain NASA photographs the face helper
`fotela-faces` has to get right before fotela uses a face model
(`src/faces.rs`). They are real photographs, not synthetic: their sources,
why each is in the public domain and how they were made smaller are in
`faces/README.md`.
