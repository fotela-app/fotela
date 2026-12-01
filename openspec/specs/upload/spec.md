# upload Specification

## Purpose

Getting a file from another device into a library over HTTP, resumably, by one interface the phone apps, the page and `fotela push` share.

## Requirements

### Requirement: An uploaded file is imported like a local one
A file received by upload SHALL become the same asset as importing that file locally: an original with the same bytes and the same name rule, and a sidecar whose facts are the same; the `sources` kind is `upload`.

#### Scenario: Upload versus import
- **WHEN** a folder's files are uploaded one by one into one empty library and the folder is imported into another
- **THEN** each file's original has the same relative path and bytes in both libraries, and the two sidecars differ only in `asset_id`, `imported_at` and `sources`

### Requirement: The server says it can resume uploads
The server SHALL answer `OPTIONS` on a library's upload route with `200` and an `Upload-Limit` header, without credentials, and SHALL send exactly one `104 (Upload Resumption Supported)` response naming the upload in `Location` while it receives the body of each upload whose request speaks the resumable-upload protocol (it carries `Upload-Complete`, `Upload-Incomplete` or `Upload-Draft-Interop-Version`), before the final response, and none to any other request.

#### Scenario: Apple's preflight and upload
- **WHEN** a client sends `OPTIONS`, then a `POST` with a file's bytes as the body and `Upload-Incomplete: ?0`
- **THEN** the `OPTIONS` answer is `200` with `Upload-Limit`, and the `POST` receives one `104` with `Location` followed by `201`

#### Scenario: A client that does not speak the protocol
- **WHEN** a `POST` carries none of those headers
- **THEN** it receives no `104`, and its final answer still names the upload in `Location` and `Upload-Offset`

#### Scenario: No cross-site permission
- **WHEN** the preflight is sent with an `Origin` of another site
- **THEN** the answer carries no `Access-Control-*` header

#### Scenario: Only uploads get an interim response
- **WHEN** another request is made on the same connection after an upload, and on a new connection
- **THEN** neither answer is preceded by a `104`

### Requirement: An interrupted upload continues from where it stopped
An upload cut off at any byte SHALL be continued with `PATCH` from the offset `HEAD` reports, and SHALL never produce a truncated asset.

#### Scenario: Connection lost at 60%
- **WHEN** the connection drops after 60% of a file, the client asks with `HEAD` and sends the rest with `PATCH`
- **THEN** only the remainder is sent, and the asset's content hash is the file's

#### Scenario: The wrong offset
- **WHEN** a `PATCH` names an offset other than the one recorded
- **THEN** the answer is `409` with the recorded `Upload-Offset`, and nothing is appended

#### Scenario: The server is killed mid-body
- **WHEN** `serve` is killed while receiving a body and started again
- **THEN** `HEAD` reports an offset no larger than what arrived, and continuing from it gives the file's content hash

### Requirement: Nothing is stored for someone who may not write
An upload SHALL be refused before any byte is stored unless its device token or session belongs to an account with write access to the library, and SHALL be refused for an external library.

#### Scenario: A reader, nobody and an external library
- **WHEN** a reader's token uploads, a request without credentials uploads, and a writer uploads to an external library
- **THEN** the answers are `403`, `401` and a refusal naming the external library, and nothing is kept for any of them

### Requirement: An upload belongs to the account that created it
`HEAD`, `PATCH` and `DELETE` on an upload SHALL answer `404` for any account but the one that created it.

#### Scenario: Another account's upload
- **WHEN** a second writer of the same library sends `HEAD` to the first writer's upload
- **THEN** the answer is `404`

### Requirement: Content the library has is not uploaded again
The server SHALL say which of a list of content hashes a library lacks, and SHALL answer an upload whose stated hash the library already has as a duplicate, without storing or importing its body. Content that is in the trash SHALL be listed as trashed rather than missing.

#### Scenario: A second backup of the same photos
- **WHEN** a client asks which of ten hashes are missing after uploading those ten files, then uploads one of them again stating its hash
- **THEN** none is missing, and the upload is answered `200` with `Fotela-Outcome: duplicate` and the asset id

#### Scenario: A phone still has a photo that was trashed
- **WHEN** a photo is trashed and the phone asks which hashes are missing
- **THEN** the query lists it as trashed and not as missing

### Requirement: The outcome is in the response headers
The final answer to an upload SHALL carry `Fotela-Outcome` (`imported`, `duplicate`, `held` or `skipped`) and, when there is an asset, `Fotela-Asset`, because some clients can read only the headers.

#### Scenario: A client that reads only headers
- **WHEN** a new photo is uploaded
- **THEN** the response headers say `imported` and name the new asset

### Requirement: An upload never brings back purged content
An upload of content that was purged from the library SHALL be skipped with the reason, and the hash query SHALL report such content as purged rather than missing.

#### Scenario: A phone still has a photo that was purged
- **WHEN** a photo is purged, then the phone asks which hashes are missing and uploads the photo anyway
- **THEN** the query lists it as purged, the upload is answered `422` with `Fotela-Outcome: skipped`, and the library is unchanged

### Requirement: A stated hash is checked
An upload whose bytes do not match its `Fotela-Content-Hash` SHALL be refused with `400`, and nothing SHALL be imported.

#### Scenario: A wrong hash
- **WHEN** a file is uploaded with another file's hash
- **THEN** the answer is `400`, the library is unchanged and nothing is kept for the upload

### Requirement: A Live Photo's two halves become one asset
Two uploads by the same account to the same library with the same `Fotela-Group` and `Fotela-Parts: 2` SHALL be imported together as one unit, in either order, once both are complete; the first SHALL be answered `held`.

#### Scenario: Picture first, then video
- **WHEN** a Live Photo's picture is uploaded with a group key, then its video with the same key
- **THEN** the picture's answer says `held`, the video's names one asset, and that asset has the video as its live video

#### Scenario: The video never comes
- **WHEN** a held picture's partner has not completed after 24 hours
- **THEN** the picture is imported on its own

### Requirement: A completed upload is never lost
An upload whose last byte has arrived SHALL be imported even if the server stops before importing it.

#### Scenario: Killed between the last byte and the import
- **WHEN** `serve` is killed after an upload's body is complete and before it is imported, and started again
- **THEN** the file is imported, once

#### Scenario: Killed after the original is in place and before its sidecar
- **WHEN** `serve` is killed after a held half's original reached its final path and before its sidecar was written, and started again
- **THEN** the original gets its sidecar, `verify --full` reports no orphan, and the library has one asset for it

### Requirement: Abandoned uploads are removed
An incomplete upload not continued for 7 days SHALL be removed.

#### Scenario: A phone that never comes back
- **WHEN** an upload stops at 30% and nothing touches it for 7 days
- **THEN** its bytes are removed and `HEAD` answers `404`

### Requirement: Routes that take JSON still refuse anything else
Every route that took a JSON body before this change SHALL still refuse a change whose `Content-Type` is not `application/json`, with a session and with a device token.

#### Scenario: A file sent where JSON is expected
- **WHEN** a request with a device token posts a file's bytes to `POST /api/v1/devices` and to the operations route
- **THEN** both answers are `415` and nothing is recorded

### Requirement: A file that cannot fit is refused before it is sent
An upload whose declared length exceeds `Upload-Limit` or the free space of the originals' disk SHALL be refused before any byte is stored.

#### Scenario: Not enough room
- **WHEN** an upload declares more bytes than the disk has free
- **THEN** the answer is `507` and nothing is kept for it

### Requirement: An upload of trashed content restores it
An upload of content that is in the trash SHALL restore its asset, whether or not the upload states the hash, and SHALL be answered as a duplicate naming the asset.

#### Scenario: Uploaded without a hash
- **WHEN** a trashed photo is uploaded without stating its hash
- **THEN** the answer is `duplicate` with the asset's id, and the asset is in the timeline

#### Scenario: Uploaded with its hash
- **WHEN** a trashed photo is uploaded stating its hash
- **THEN** the answer is `200` and `duplicate` with the asset's id, and the asset is in the timeline
