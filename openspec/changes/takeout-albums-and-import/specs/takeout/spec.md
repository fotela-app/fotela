# Spec Delta

## ADDED Requirements

### Requirement: An album folder becomes an album
Each album folder of the export SHALL become one album holding the library's assets whose files are in that folder, and a second run SHALL add nothing.

#### Scenario: A photo in a year folder and an album folder
- **WHEN** the same picture is in `Photos from 2019` and in an album folder
- **THEN** there is one asset and it is in that album

### Requirement: Year folders are not albums
Folders Google creates for years SHALL NOT become albums.

#### Scenario: `Photos from 2019`
- **WHEN** the export has only year folders
- **THEN** no album is created

### Requirement: Files not in the library can be imported in the same run
With `--import`, a media file of the export that is not in the library SHALL be imported before its sidecar is read, and SHALL get the same metadata as if it had been imported beforehand.

#### Scenario: A new file with a caption
- **WHEN** the export has a file the library lacks, with a description in its sidecar
- **THEN** after the run the asset exists and has the description
