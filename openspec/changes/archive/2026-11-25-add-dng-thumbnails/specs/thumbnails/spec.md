# Spec Delta

## ADDED Requirements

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
