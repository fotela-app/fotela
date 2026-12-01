## Purpose

What a thumbnail of an asset is guaranteed to be, so that the timeline shows a picture correctly or shows a placeholder, and never something subtly wrong.

## ADDED Requirements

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
