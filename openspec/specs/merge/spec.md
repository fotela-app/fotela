# merge Specification

## Purpose

Making one asset out of two that are halves of the same thing.

## Requirements

### Requirement: Merging moves no file and loses nothing a person decided
After a merge every original SHALL be at the path it had, the kept asset SHALL have the blobs of both, and what a person decided about either SHALL apply to the kept asset. A merge SHALL write no journal record: the kept sidecar and the stub left at the absorbed sidecar's key are its whole record.

#### Scenario: A tag on the absorbed half
- **WHEN** the absorbed asset had a tag and is merged
- **THEN** the kept asset has the tag and the timeline shows one asset

#### Scenario: The same field edited on both
- **WHEN** both assets had their title set, the absorbed one later, and they are merged
- **THEN** the kept asset has the later title

#### Scenario: Nothing recorded in the journal
- **WHEN** two assets are merged
- **THEN** the journal has the same records as before

### Requirement: Only a picture and its video are merged
`fotela merge` SHALL merge only an asset whose primary file is a picture and that has no video half with an asset that is one video file, SHALL refuse anything else and change nothing, and SHALL only report what it would do without `--apply`.

#### Scenario: Two pictures
- **WHEN** two picture assets are named
- **THEN** the command refuses and both sidecars are unchanged

#### Scenario: A dry run
- **WHEN** `fotela merge` is run without `--apply`
- **THEN** it says what would be merged and no file under the data directory changes

### Requirement: References to the absorbed asset still resolve
Journal records and URLs naming the absorbed asset SHALL resolve to the kept asset, live and after a rebuild.

#### Scenario: Rebuild after merge
- **WHEN** the index is deleted and rebuilt
- **THEN** the rows equal the live index's

#### Scenario: An operation naming the absorbed asset
- **WHEN** a tag is added to the absorbed asset's id after the merge
- **THEN** the kept asset has the tag

### Requirement: An interrupted merge heals or is reported
A merge killed at any point SHALL be completed on the next start of a writing command, and until then SHALL be reported by `verify`.

#### Scenario: Killed between the two sidecars
- **WHEN** the process is killed after the kept sidecar is written and before the stub
- **THEN** the next start completes the merge

#### Scenario: Before anything repairs it
- **WHEN** `verify` runs on a directory whose merge was interrupted
- **THEN** it reports an interrupted merge

### Requirement: The content identifier is recorded as a fact
The extractor SHALL record Apple's content identifier of a picture or a video in the sidecar as `exif.content_identifier` when the file carries one of the shape of a UUID, and SHALL omit the key otherwise. `fotela reextract` SHALL add it to sidecars written by an older extractor without changing any other fact.

#### Scenario: A sidecar from an older extractor
- **WHEN** `fotela reextract --apply` runs on a library imported before this change
- **THEN** sidecars of files that carry an identifier gain it, and no other field of any sidecar changes

#### Scenario: A file without one
- **WHEN** a picture without the identifier is imported
- **THEN** its sidecar has no `content_identifier` key

### Requirement: Halves of a Live Photo are found by their identifier
The pairing repair SHALL merge a picture and a video only when both carry the same content identifier and no other asset of the library outside the trash carries it, and SHALL report what it would do without `--apply`.

#### Scenario: Same name, different identifier
- **WHEN** two files share a name stem but not the identifier
- **THEN** they are not merged

#### Scenario: Three assets share an identifier
- **WHEN** two pictures and one video carry the same identifier
- **THEN** none is merged and the group is listed
