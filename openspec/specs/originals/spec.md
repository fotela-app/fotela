# originals Specification

## Purpose

How the original file of an asset is served to the browser, so that what a person downloads or plays is exactly what the library keeps, and so that looking at the library never changes it.

## Requirements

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

### Requirement: A part of the original can be asked for
The route SHALL announce `Accept-Ranges: bytes` and SHALL answer a request for one byte range with 206, a `Content-Range` naming the part and the full length, and exactly those bytes.

#### Scenario: From one offset to another
- **WHEN** `Range: bytes=100-199` is sent for a file of 1000 bytes
- **THEN** the answer is 206 with `Content-Range: bytes 100-199/1000` and the 100 bytes at that offset

#### Scenario: From an offset to the end
- **WHEN** `Range: bytes=900-` is sent for a file of 1000 bytes
- **THEN** the answer is 206 with `Content-Range: bytes 900-999/1000`

#### Scenario: The last bytes
- **WHEN** `Range: bytes=-50` is sent for a file of 1000 bytes
- **THEN** the answer is 206 with `Content-Range: bytes 950-999/1000`

#### Scenario: An end past the end of the file
- **WHEN** `Range: bytes=900-5000` is sent for a file of 1000 bytes
- **THEN** the answer is 206 with `Content-Range: bytes 900-999/1000`

#### Scenario: No range
- **WHEN** no `Range` header is sent
- **THEN** the answer is 200 with the whole file and `Accept-Ranges: bytes`

### Requirement: A range that cannot be met is refused, and one that is not understood is ignored
A single range that starts at or past the end of the file SHALL be answered with 416 and `Content-Range: bytes */<length>`. A `Range` header that is not a single byte range SHALL be ignored and the whole file sent.

#### Scenario: Start past the end
- **WHEN** `Range: bytes=1000-` is sent for a file of 1000 bytes
- **THEN** the answer is 416 with `Content-Range: bytes */1000` and no file content

#### Scenario: Several ranges
- **WHEN** `Range: bytes=0-9,20-29` is sent
- **THEN** the answer is 200 with the whole file

#### Scenario: Not a byte range
- **WHEN** `Range: lines=1-2` or `Range: bytes=abc` is sent
- **THEN** the answer is 200 with the whole file

### Requirement: The original names its content
The answer SHALL carry an `ETag` derived from the content hash of the file, SHALL answer a matching `If-None-Match` with 304, and SHALL honour `If-Range`: a range is served only when the validator given matches, otherwise the whole file.

#### Scenario: Revalidation
- **WHEN** the original is requested with `If-None-Match` set to the `ETag` of an earlier answer
- **THEN** the answer is 304 with no body

#### Scenario: Resuming against the same content
- **WHEN** a range is requested with `If-Range` set to the current `ETag`
- **THEN** the answer is 206

#### Scenario: Resuming against other content
- **WHEN** a range is requested with `If-Range` set to some other value
- **THEN** the answer is 200 with the whole file

### Requirement: The original keeps the name it was imported under
The answer SHALL carry a `Content-Disposition` that lets the browser show the file in place and gives the file name recorded at import as the name to save under.

#### Scenario: A name with characters outside ASCII
- **WHEN** the original of an asset imported as `全家福 2019.jpg` is requested
- **THEN** the header carries that name in a form browsers decode to the same characters

#### Scenario: No recorded name
- **WHEN** the asset has no original name
- **THEN** the header still allows showing in place and suggests no name

### Requirement: What is not there is not found
An asset id that does not exist, is in the trash, or is not a well-formed id SHALL be answered with 404 and `Cache-Control: no-store`.

#### Scenario: Unknown asset
- **WHEN** `/o/` is requested with an id no asset has
- **THEN** the answer is 404 with `no-store`

#### Scenario: Trashed asset
- **WHEN** the original of an asset in the trash is requested
- **THEN** the answer is 404

### Requirement: Serving an original changes nothing and is bounded
Serving an original SHALL NOT write anywhere in the data directory, SHALL NOT read the file into memory as a whole, and SHALL be subject to the same `Host` rules as every other route: a loopback name or the host of a named origin.

#### Scenario: Truth files after a download
- **WHEN** originals have been fetched whole and in ranges
- **THEN** every file under `originals/` and `meta/` and the index are byte for byte what they were, and nothing new is under `derived/`

#### Scenario: A large video
- **WHEN** a video much larger than the memory one request is allowed is fetched
- **THEN** it arrives complete and the server's memory use does not grow by its size

#### Scenario: A foreign host name
- **WHEN** `/o/<asset_id>` is requested with a `Host` that is neither a loopback name nor the host of a named origin
- **THEN** the answer is 403

#### Scenario: Thumbnails keep being made during a download
- **WHEN** a long download of an original is in progress
- **THEN** thumbnail requests are answered without waiting for it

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
