# Spec Delta

## MODIFIED Requirements

### Requirement: Content the library has is not uploaded again
The server SHALL say which of a list of content hashes a library lacks, and SHALL answer an upload whose stated hash the library already has as a duplicate, without storing or importing its body. Content that is in the trash SHALL be listed as trashed rather than missing.

#### Scenario: A second backup of the same photos
- **WHEN** a client asks which of ten hashes are missing after uploading those ten files, then uploads one of them again stating its hash
- **THEN** none is missing, and the upload is answered `200` with `Fotela-Outcome: duplicate` and the asset id

#### Scenario: A phone still has a photo that was trashed
- **WHEN** a photo is trashed and the phone asks which hashes are missing
- **THEN** the query lists it as trashed and not as missing

## ADDED Requirements

### Requirement: An upload of trashed content restores it
An upload of content that is in the trash SHALL restore its asset, whether or not the upload states the hash, and SHALL be answered as a duplicate naming the asset.

#### Scenario: Uploaded without a hash
- **WHEN** a trashed photo is uploaded without stating its hash
- **THEN** the answer is `duplicate` with the asset's id, and the asset is in the timeline

#### Scenario: Uploaded with its hash
- **WHEN** a trashed photo is uploaded stating its hash
- **THEN** the answer is `200` and `duplicate` with the asset's id, and the asset is in the timeline
