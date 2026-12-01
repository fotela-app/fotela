# thumbnails Specification

## Purpose

What a thumbnail of an asset is guaranteed to be, so that the timeline shows a picture correctly or shows a placeholder, and never something subtly wrong.

## Requirements

### Requirement: A thumbnail keeps the colour profile of its picture
When the decoded picture comes with an RGB ICC colour profile, the thumbnail SHALL embed that profile byte for byte, and its pixel values SHALL NOT be converted to another colour space.

#### Scenario: Display P3 HEIC through the decoder that ships with fotela
- **WHEN** a thumbnail is made of a HEIC file whose colour profile is Display P3, using the bundled decoder
- **THEN** the thumbnail JPEG embeds an ICC profile identical to the one the decoder wrote

#### Scenario: JPEG with an embedded profile
- **WHEN** a thumbnail is made of a JPEG that embeds an RGB ICC profile
- **THEN** the thumbnail JPEG embeds the same profile bytes

#### Scenario: Both sizes
- **WHEN** the 256 and the 1440 thumbnail of the same profiled picture are made
- **THEN** both embed the profile

### Requirement: A picture without a profile gets none
When the decoded picture comes with no colour profile, the thumbnail SHALL NOT embed one.

#### Scenario: Untagged JPEG
- **WHEN** a thumbnail is made of a JPEG with no ICC profile
- **THEN** the thumbnail has no ICC profile

#### Scenario: HEIC without a profile through the decoder that ships with fotela
- **WHEN** a thumbnail is made of a HEIC file that has no ICC profile, using the bundled decoder
- **THEN** the thumbnail has no ICC profile and is cached like any other

### Requirement: A thumbnail made by a decoder that cannot carry a profile is not kept
When a HEIC file is decoded by a program whose output format cannot carry a colour profile, the thumbnail SHALL still be produced, SHALL NOT be written to the thumbnail cache, and SHALL be answered with `Cache-Control: no-store`.

#### Scenario: HEIC through the ffmpeg fallback
- **WHEN** a thumbnail of a HEIC asset is requested and the decoder in use is ffmpeg
- **THEN** the response is a JPEG with no ICC profile, carries `Cache-Control: no-store`, and nothing is added under `derived/`

#### Scenario: The bundled decoder appears later
- **WHEN** the same thumbnail is requested after fotela is restarted with the bundled decoder present
- **THEN** the thumbnail is made by the bundled decoder, embeds the profile, and is cached

### Requirement: A profile that does not describe RGB is not attached
Thumbnails are RGB. A profile whose colour space is not RGB, or that cannot be read as an ICC profile, SHALL NOT be embedded.

#### Scenario: Greyscale picture with a grey profile
- **WHEN** a thumbnail is made of a greyscale JPEG that embeds a grey ICC profile
- **THEN** the thumbnail is produced and has no ICC profile

### Requirement: Thumbnails made before this change are not served
A thumbnail cached before profiles were carried SHALL NOT be returned for a request made after; the version in thumbnail URLs and cache keys SHALL differ from the one used before.

#### Scenario: A library with an existing thumbnail cache
- **WHEN** the timeline of a library with cached version 1 thumbnails is opened after the change
- **THEN** the thumbnail URLs carry version 2 and the thumbnails are generated afresh

### Requirement: A DNG gets a thumbnail from the helper that ships with fotela
When the RAW helper that ships with fotela is present and has passed its check, a thumbnail SHALL be made of a DNG asset at both sizes by developing its sensor data, and SHALL be cached like any other thumbnail.

#### Scenario: Uncompressed DNG without an embedded preview
- **WHEN** the 256 and the 1440 thumbnail of a DNG asset that holds only sensor data are requested
- **THEN** both are answered with a JPEG whose longer edge is at most the requested size, and both are found under `derived/` afterwards

#### Scenario: The timeline says a DNG has a thumbnail
- **WHEN** the timeline is listed with a working helper
- **THEN** a DNG item says a thumbnail can be made of it

#### Scenario: A second request
- **WHEN** the same DNG thumbnail is requested again
- **THEN** the cached bytes are returned and the helper is not run

### Requirement: Users install nothing to see DNG thumbnails
The RAW helper SHALL be a program that comes with fotela and is found next to the `fotela` executable. fotela SHALL NOT look for a RAW developer among the programs installed on the computer and SHALL NOT download one.

#### Scenario: A build directory or an unpacked release
- **WHEN** `fotela serve` starts with the helper next to the executable
- **THEN** its start-up output names the helper as included, and DNG thumbnails are made

#### Scenario: Nothing leaves the machine
- **WHEN** a DNG thumbnail is made
- **THEN** no network connection is opened by fotela or by the helper

### Requirement: The RAW helper is used only after it develops a known picture correctly
Before its first use in a process, the helper SHALL be given a known synthetic DNG, and SHALL be used only if what it returns has the right size and the right colours in each quarter. A helper that fails, is missing, or cannot be run SHALL NOT be used.

#### Scenario: The helper is missing
- **WHEN** a DNG thumbnail is requested and there is no helper next to the executable
- **THEN** the answer is 404 with `Cache-Control: no-store`, nothing is added under `derived/`, and the timeline says no thumbnail can be made of DNG

#### Scenario: A program that answers wrongly
- **WHEN** the program found in the helper's place returns a picture of the wrong size or colours for the known DNG
- **THEN** it is not used, and DNG thumbnails are absent as if it were missing

#### Scenario: Start-up says which it is
- **WHEN** `fotela serve` starts without a usable helper
- **THEN** its start-up output says that DNG photos will show a placeholder

### Requirement: A DNG thumbnail is upright
A DNG thumbnail SHALL be turned exactly once, by the orientation recorded for the asset at import.

#### Scenario: Recorded orientations 1, 3, 6 and 8
- **WHEN** thumbnails are made of DNG files that differ only in recorded orientation
- **THEN** each is turned as its orientation says: unchanged, half a turn, a quarter turn clockwise, a quarter turn anticlockwise

#### Scenario: A sideways DNG has a tall thumbnail
- **WHEN** a thumbnail is made of a landscape-stored DNG whose recorded orientation is 6
- **THEN** the thumbnail is taller than it is wide

### Requirement: A DNG that cannot be developed has no thumbnail
When the helper fails on a file, exceeds its time limit, or returns something that is not a picture, the thumbnail SHALL be absent: 404 with `Cache-Control: no-store`, and nothing cached. A failing helper SHALL NOT take the server down.

#### Scenario: A truncated DNG
- **WHEN** a thumbnail is requested of a DNG whose sensor data is cut short
- **THEN** the answer is 404 with `no-store`, nothing is added under `derived/`, and the next request for another asset is answered normally

#### Scenario: A DNG kind the helper does not know
- **WHEN** the helper reports that it cannot develop a file
- **THEN** the answer is 404 with `no-store` and the page shows its placeholder

### Requirement: A DNG thumbnail carries no colour profile
The developed picture is in sRGB. A DNG thumbnail SHALL NOT embed an ICC profile and SHALL NOT be treated as provisional.

#### Scenario: Developed DNG
- **WHEN** a thumbnail is made of a DNG
- **THEN** the JPEG has no ICC profile and is answered with the cache headers of an ordinary thumbnail

### Requirement: A video gets a thumbnail of one frame
When a video decoder is present and has passed its check, a thumbnail SHALL be made of a video asset at both sizes from a single frame, and SHALL be cached like any other thumbnail.

#### Scenario: A video in the timeline
- **WHEN** the 256 and the 1440 thumbnail of a video asset are requested
- **THEN** both are answered with a JPEG whose longer edge is at most the requested size, and both are found under `derived/` afterwards

#### Scenario: The timeline says a video has a thumbnail
- **WHEN** the timeline is listed with a working video decoder
- **THEN** a video item says a thumbnail can be made of it

### Requirement: The frame is chosen by a fixed rule
The frame SHALL be the one shown one second into the video. For a video shorter than two seconds it SHALL be the one at half its length, and when the length is unknown or no frame is found there, the first frame. The same file SHALL always give the same frame.

#### Scenario: A clip whose picture changes after the first instant
- **WHEN** a thumbnail is made of a three-second clip that is one colour for its first half second and another afterwards
- **THEN** the thumbnail has the second colour

#### Scenario: A one-second clip
- **WHEN** a thumbnail is made of a clip one second long
- **THEN** a thumbnail is produced, from the frame at half a second

#### Scenario: Asked twice
- **WHEN** the thumbnail of the same video is made twice with the cache emptied in between
- **THEN** the two have the same pixels

### Requirement: A video thumbnail is upright
The frame SHALL be turned as the video's own rotation says, exactly once.

#### Scenario: A phone video held upright
- **WHEN** a thumbnail is made of a video stored 1920 x 1080 with a quarter-turn rotation
- **THEN** the thumbnail is taller than it is wide and its top is the top of the scene

### Requirement: The video decoder ships with fotela
Frames SHALL be taken by a program that comes with fotela, found in a folder next to the executable. A decoder installed on the computer SHALL be used only when that folder is absent. fotela SHALL NOT download a decoder, and the decoder SHALL NOT open network connections whatever the file says.

#### Scenario: The folder is present
- **WHEN** `fotela serve` starts with the decoder folder next to the executable
- **THEN** its start-up output names the video decoder as included

#### Scenario: Only an installed ffmpeg
- **WHEN** the folder is absent and an `ffmpeg` that passes the check is installed
- **THEN** the start-up output names it as found on this computer, and video thumbnails are made

### Requirement: A video decoder is used only after it extracts a known frame correctly
Before its first use in a process, each candidate SHALL be given a known clip, and SHALL be used only if the frame it returns has the right size, is upright, and has the right colours in each quarter for the moment asked for.

#### Scenario: No decoder
- **WHEN** a video thumbnail is requested and no candidate passes
- **THEN** the answer is 404 with `Cache-Control: no-store`, nothing is added under `derived/`, the timeline says no thumbnail can be made of video, and the video still plays

#### Scenario: A decoder that ignores rotation or the moment asked for
- **WHEN** a candidate returns the known clip's frame sideways, or its first frame
- **THEN** it is not used

### Requirement: A video frame that would look wrong is not shown
A thumbnail SHALL NOT be made of a video whose brightness is coded as HLG or PQ (HDR), nor of a video whose recorded size is over 4 GiB, nor of a file the decoder fails on, times out on, or returns no picture for. The answer SHALL be 404 with `Cache-Control: no-store` and nothing cached.

#### Scenario: An HDR phone video
- **WHEN** a thumbnail is requested of a video marked as HLG
- **THEN** the answer is 404 with `no-store`, and the page shows its placeholder

#### Scenario: A truncated video
- **WHEN** a thumbnail is requested of a video cut short before its index
- **THEN** the answer is 404 with `no-store` and the server keeps answering other requests

#### Scenario: A very large video
- **WHEN** a thumbnail is requested of a video whose recorded size is over 4 GiB
- **THEN** the answer is 404 with `no-store`, the file is not copied or decoded, and the video still plays

#### Scenario: A codec the decoder does not have
- **WHEN** the decoder in use cannot decode the video's codec
- **THEN** the answer is 404 with `no-store`

### Requirement: A video thumbnail carries no colour profile
A video thumbnail SHALL NOT embed an ICC profile and SHALL NOT be treated as provisional.

#### Scenario: An ordinary phone video
- **WHEN** a thumbnail is made of an 8-bit video
- **THEN** the JPEG has no ICC profile and is answered with the cache headers of an ordinary thumbnail

### Requirement: A DNG thumbnail is toned for display
A DNG thumbnail SHALL be developed with a fixed tone (a black point, the sRGB transfer function and an S-shaped contrast curve, the same for every file), and the DNG's `BaselineExposure`, when present and between −4 and 4, SHALL be applied as an exposure change before it. The same original SHALL always give the same thumbnail.

#### Scenario: Black stays black and white stays white
- **WHEN** a DNG whose sensor values are zero in one area and at the white level in another is developed
- **THEN** the first area is within 2 of 0 and the second within 2 of 255 in every channel

#### Scenario: A file that asks for more exposure comes out brighter
- **WHEN** two DNGs that differ only in a `BaselineExposure` of 1 are developed
- **THEN** every quarter of the one with the tag is at least as bright in every channel, and brighter in at least one

#### Scenario: Thumbnails made before the tone are not served
- **WHEN** a thumbnail is requested after this change
- **THEN** it is looked up under the new thumbnail version, so one cached before is not served
