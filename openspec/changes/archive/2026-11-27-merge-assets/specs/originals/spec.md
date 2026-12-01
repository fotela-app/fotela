# Spec Delta

## MODIFIED Requirements

### Requirement: The original is served exactly as stored
`GET /o/<asset_id>` SHALL answer with the bytes of the asset's primary file, unchanged, with a `Content-Length` equal to its size and the `Content-Type` recorded for it at import. `GET /o/<asset_id>?role=<role>` SHALL answer in the same way, under every other requirement of this capability, with the asset's file of that role; `role=primary` is the primary file.

#### Scenario: A JPEG
- **WHEN** the original of a JPEG asset is requested
- **THEN** the answer is 200, `Content-Type: image/jpeg`, and the body is byte for byte the imported file

#### Scenario: A type the browser cannot show
- **WHEN** the original of a HEIC or DNG asset is requested
- **THEN** the body is the stored file, not a converted picture

#### Scenario: HEAD
- **WHEN** the same address is asked for with HEAD
- **THEN** the headers are those of GET and there is no body

#### Scenario: A Live Photo's video
- **WHEN** `/o/<asset_id>?role=live_video` is requested for an asset that has a video half
- **THEN** the answer is the video file byte for byte, with its own type, ranges, and its own content hash as `ETag`

## ADDED Requirements

### Requirement: A role the asset does not have is not found
A request naming a role of which the asset has no file SHALL be answered 404.

#### Scenario: A plain picture
- **WHEN** `/o/<asset_id>?role=live_video` is requested for an asset with one file
- **THEN** the answer is 404

### Requirement: The id of a merged asset still opens
A request for an original or a thumbnail naming an asset that was merged into another SHALL be answered as if it named the asset it was merged into.

#### Scenario: An old address
- **WHEN** `/o/<id of the absorbed asset>` is requested after a merge
- **THEN** the answer is the kept asset's primary file
