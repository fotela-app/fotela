# Test fixtures

All files here were generated for this repository; none comes from a camera
or from anyone's photo library.

| File | How it was made |
|---|---|
| `exif.jpg` | `ffmpeg -f lavfi -i testsrc=size=320x240 -frames:v 1`, then an EXIF APP1 segment added (DateTimeOriginal 2019:06:12 08:31:00, OffsetTimeOriginal +08:00, Apple / iPhone 8, orientation 6, GPS 22°16'41.88"N 114°10'28.92"E) |
| `exif.heic` | `sips -s format heic exif.jpg` (macOS), which carries the EXIF over |
| `exposure.heic` | `testkit::photo_jpeg(&camera_spec(), 64, 48)` of `extract.rs` (a lens, 35 mm, 35 mm in 35 mm terms, f/4, 1/500 s, ISO 100, 0 EV), then `sips -s format heic` |
| `clip.mov` | `ffmpeg -f lavfi -i testsrc=size=320x240:rate=30 -t 1 -c:v libx264 -metadata creation_time=2019-06-12T00:31:00Z -metadata com.apple.quicktime.creationdate=2019-06-12T08:31:00+0800 -movflags use_metadata_tags` |
| `clip.mp4` | the same picture, MP4 container, only `creation_time=2019-06-12T00:31:00Z` |

`tests/extract.rs` checks the extractor against these, and against `ffprobe`
when it is installed.
