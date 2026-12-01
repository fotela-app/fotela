# external-library Specification

## Purpose

Indexing a folder of photos where it is, without changing it.

## Requirements

### Requirement: An external folder is never written to
No command SHALL create, change, rename or remove anything under an external library's folder.

#### Scenario: Index, view, trash, purge
- **WHEN** the library is scanned, browsed with thumbnails, an asset trashed and the trash emptied
- **THEN** every file under the folder has the same name, size, time and content as before

### Requirement: Its assets behave like any others
Assets of an external library SHALL appear in timelines, get thumbnails, serve their originals and accept tags, albums and edits like assets of an internal library.

#### Scenario: A favourite
- **WHEN** an external asset is made a favourite
- **THEN** the journal under `meta/<slug>/` records it and the folder is unchanged

### Requirement: A moved file is the same asset
A file found at a new path with the content of a known asset whose old path is gone SHALL be the same asset, keeping what a person decided.

#### Scenario: A renamed folder
- **WHEN** a subfolder is renamed and the library rescanned
- **THEN** the asset count is unchanged and tags are kept

### Requirement: Changed content is a new asset
A file whose content changed SHALL become a new asset, and the old asset SHALL be tagged `original missing` with its metadata kept.

#### Scenario: An edit in place
- **WHEN** a picture is edited by another program and the library rescanned
- **THEN** there is a new asset for it and the old one carries the tag `original missing`

### Requirement: A lost original is recorded as a tag
An asset whose content is nowhere in the folder SHALL be tagged `original missing` by the scan, through the existing tag operation with actor `scan`, and the tag SHALL be removed by the scan that finds the content again.

#### Scenario: A file deleted and put back
- **WHEN** a file is deleted, the library rescanned, the file put back and the library rescanned again
- **THEN** the asset carries the tag after the first rescan and not after the second, and it is the same asset

#### Scenario: An asset of two files
- **WHEN** a picture and its video were merged into one asset, the video file is deleted and the library rescanned twice
- **THEN** the asset is tagged once, and it loses the tag only when both files are found again

#### Scenario: A walk that could not read everything
- **WHEN** a subfolder cannot be read during a scan
- **THEN** no asset is tagged `original missing` in that run and the report says why

### Requirement: An asset that lost its original serves none
An asset tagged `original missing` SHALL NOT be answered with a file's bytes as its original, and no new thumbnail SHALL be made for it.

#### Scenario: The path now holds another picture
- **WHEN** a picture was edited in place, the library rescanned and the old asset's original requested
- **THEN** the answer is "not found", and the new asset's original is the edited file

#### Scenario: The folder is not there
- **WHEN** the folder's disk is unmounted and an asset's original is requested
- **THEN** the answer is "not found", not an error, and a thumbnail cached earlier is still shown

#### Scenario: The file changed size since the last scan
- **WHEN** a picture was edited in place and its original or a new thumbnail is requested before the library is rescanned
- **THEN** the answer is "not found"

### Requirement: An unreachable folder stops the scan
When the folder is not a readable directory, or holds no file while the library has assets, `scan` SHALL fail with a message saying the library is offline, exit with code 2 and change nothing, unless the empty folder was accepted explicitly.

#### Scenario: The disk is unmounted
- **WHEN** the folder's disk is unmounted and `scan` runs
- **THEN** it exits with code 2, no asset is tagged `original missing` and no sidecar or journal file changed

### Requirement: An interrupted scan continues
A scan SHALL commit each new asset on its own, and a scan run after an interrupted one SHALL keep the assets already created and SHALL NOT hash again a file whose size and modification time are unchanged.

#### Scenario: Killed half-way through a first scan
- **WHEN** a first scan is killed after some assets were created and `scan` runs again
- **THEN** every file is one asset, the earlier assets keep their ids, and the second run hashed only the files the first had not finished

### Requirement: Purged content does not come back
A file whose content was purged from the library SHALL NOT become an asset again when the library is rescanned.

#### Scenario: Rescan after a purge
- **WHEN** an asset is purged and the library rescanned
- **THEN** the file is still in the folder and the library has no asset for it

### Requirement: Nothing else may write an external library's blobs
`import` and `repair --adopt-orphans` SHALL refuse an external library.

#### Scenario: Import into an external library
- **WHEN** `fotela import <path> --library <external slug>` runs
- **THEN** it is refused and the folder is unchanged

### Requirement: Verify reports an external library's files in their own terms
`verify` SHALL report a listed file that is gone or changed with a finding kind of its own, SHALL NOT report files the scan has not indexed, and SHALL report an unreachable folder once instead of every file.

#### Scenario: A file not yet scanned
- **WHEN** a new file is put in the folder and `verify` runs before `scan`
- **THEN** verify reports nothing about it

### Requirement: Deleting only hides
Purging an asset of an external library SHALL NOT remove its file.

#### Scenario: Trash emptied
- **WHEN** the collector purges an external asset
- **THEN** the file is still in the folder

### Requirement: The index of an external library can be rebuilt
`fotela rebuild` SHALL restore an external library's rows from `meta/<slug>/` alone, without reading the folder.

#### Scenario: The folder is offline
- **WHEN** the folder's disk is unmounted and `rebuild` runs
- **THEN** the timeline lists the assets; thumbnails not yet cached are absent
