# Spec Delta

## ADDED Requirements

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
