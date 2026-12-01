# takeout Specification

## Purpose

How fotela reads the metadata Google Takeout keeps beside each exported file into a library that already holds those files, without replacing anything the library already knows.

## Requirements

### Requirement: A Takeout folder is only read
`fotela takeout <dir> --library <slug>` SHALL NOT create, change or remove anything under `<dir>`.

#### Scenario: After an applied run
- **WHEN** the command has run with `--apply`
- **THEN** every file under `<dir>` has the same name, size, modification time and content as before

### Requirement: Nothing is recorded without --apply
Without `--apply` the command SHALL report what it would record and SHALL NOT append to any journal.

#### Scenario: A dry run
- **WHEN** the command runs without `--apply` on a folder that would date three assets
- **THEN** the report says three capture times are to be recorded, and the journal and the index are unchanged

### Requirement: A file belongs to an asset by its content
A media file in the folder SHALL be taken to be an asset of the library only when the asset's primary file has the same imported name, the same size and the same content hash.

#### Scenario: Same name, other picture
- **WHEN** the folder has `IMG_0001.jpg` whose content differs from the library's `IMG_0001.jpg` of the same size
- **THEN** nothing is recorded for that asset from it, and the report counts it as same name, different content

#### Scenario: A file not in the library
- **WHEN** a media file in the folder matches no asset by name and size
- **THEN** it is counted as not in the library and is not hashed

### Requirement: Each file finds the sidecar Google gave it
The sidecar of a media file SHALL be found by Google's naming conventions: `<name>.json`, `<name>.supplemental-metadata.json`, `<stem>.<ext>(<k>).json` for a duplicate `<stem>(<k>).<ext>`, the original's sidecar for an `-edited` copy, and a shortened sidecar name whose `title` field names the file.

#### Scenario: A duplicate
- **WHEN** the folder holds `IMG_0001(1).jpg` and `IMG_0001.jpg(1).json`
- **THEN** that sidecar is used for that file

#### Scenario: An edited copy
- **WHEN** the folder holds `IMG_0001-edited.jpg`, `IMG_0001.jpg` and `IMG_0001.jpg.json`
- **THEN** `IMG_0001.jpg.json` is used for both files

#### Scenario: A shortened name
- **WHEN** a long file name's sidecar is named with a prefix of it and its `title` is the file name
- **THEN** that sidecar is used for that file

#### Scenario: An album's metadata
- **WHEN** a folder holds `metadata.json`
- **THEN** it is never taken as a file's sidecar

### Requirement: An undated asset gets Google's capture time as UTC and a flag
When an asset has no capture time, and its sidecar's taken time differs from its upload time, the capture time SHALL be recorded as that instant in UTC with offset 0, and the asset SHALL be tagged `time zone unknown`.

#### Scenario: An undated scan with a real taken time
- **WHEN** an undated asset's sidecar has `photoTakenTime` 1436036400 and a different `creationTime`
- **THEN** its capture time becomes `2015-07-04T19:00:00` with offset 0, it is tagged `time zone unknown`, and it moves to the dated timeline

#### Scenario: A taken time within a day of the upload
- **WHEN** an undated asset's sidecar has a `photoTakenTime` less than 24 hours from its `creationTime` but not equal to it
- **THEN** its capture time is recorded as UTC, it is tagged `time zone unknown` and `date near upload`, and the report counts it as near upload

#### Scenario: Google's upload time
- **WHEN** an undated asset's sidecar has `photoTakenTime` equal to `creationTime`
- **THEN** no capture time is recorded, the asset stays undated, and the report counts it as upload time

#### Scenario: An asset the camera dated
- **WHEN** an asset already has a capture time from its file
- **THEN** its capture time is not changed and it is not tagged

### Requirement: Description, place and favourite fill only what is missing
The sidecar's non-empty description, its `geoData` place when not 0,0, and `favorited: true` SHALL be recorded for an asset that has no description, no place, or is not a favourite respectively, and SHALL NOT replace a value the asset has.

#### Scenario: A place the camera recorded
- **WHEN** an asset has a place from its EXIF and the sidecar has another
- **THEN** the asset keeps its EXIF place

#### Scenario: No place in the sidecar
- **WHEN** the sidecar's `geoData` is 0,0
- **THEN** no place is recorded

#### Scenario: A favourite
- **WHEN** the sidecar says `favorited: true` and the asset is not a favourite
- **THEN** the asset becomes a favourite

#### Scenario: Not favourited in Takeout
- **WHEN** an asset is a favourite and its sidecar does not say favorited
- **THEN** it stays a favourite

### Requirement: An asset is decided once per run
When the same content appears several times in the folder, the first file in path order that has a sidecar SHALL decide for the asset, and later copies SHALL change nothing.

#### Scenario: A photo in a year folder and an album folder
- **WHEN** the same photo is in `Photos from 2015/` and in an album folder, with different descriptions in their sidecars
- **THEN** the description of the first in path order is recorded, and the second is counted as already decided

### Requirement: Running again changes nothing
A run after an applied run on the same folder SHALL find nothing to record, and a run after an interrupted applied run SHALL record exactly what the interrupted run did not.

#### Scenario: Twice
- **WHEN** the command runs with `--apply` twice on the same folder
- **THEN** the second run records nothing and the journal has no records from it

### Requirement: The report helps choose zones
The report SHALL give, for each month that holds assets the run tags, how many it tags and the UTC offset most common among the folder's photos of that month that have both a camera time and a Google time, or that of the nearest month that has one, naming it.

#### Scenario: A summer month
- **WHEN** the dated photos of July 2015 show their camera time 4 hours behind Google's, and two undated photos of July 2015 get Google's time
- **THEN** the report's line for 2015-07 says 2 tagged and a suggested offset of −04:00
