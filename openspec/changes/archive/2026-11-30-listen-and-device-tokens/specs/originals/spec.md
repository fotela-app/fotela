# Spec Delta

## MODIFIED Requirements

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
