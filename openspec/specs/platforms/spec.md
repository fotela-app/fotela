# platforms Specification

## Purpose

What fotela guarantees on each operating system it supports.

## Requirements

### Requirement: The same library works on all three systems
A data directory written on one supported system SHALL verify clean, rebuild and serve on the other two.

#### Scenario: A data directory made on macOS
- **WHEN** the checked-in data directory is copied to a temp folder on macOS, Linux and Windows and `verify --full` runs
- **THEN** it reports no error and no warning, and `serve` answers its timeline

### Requirement: Awkward source names never import as a different file
A source file with a long path, a reserved name, a name the system rewrites, or a name differing from another only in case SHALL import with its own content or be reported, and SHALL never be imported as a different file.

#### Scenario: Two names differing in case
- **WHEN** `A.JPG` and `a.jpg` with different content are imported from one folder on Linux
- **THEN** both become assets with their own content

#### Scenario: A name ending in a dot on Windows
- **WHEN** `a.jpg.` and `a.jpg` with different content are in the source on Windows
- **THEN** each is imported with its own content or reported, and neither is imported as the other

#### Scenario: A path longer than 260 characters on Windows
- **WHEN** a file whose full path is longer than 260 characters is imported on Windows
- **THEN** it becomes an asset, or the report names it as not imported

### Requirement: A file another program holds does not stop an import
A source file that cannot be opened SHALL be reported, and the other files SHALL be imported.

#### Scenario: A locked file on Windows
- **WHEN** one source file is held open without sharing and the folder is imported
- **THEN** the report names that file and every other file is imported

### Requirement: A lost original is reported and can be restored
An asset whose sidecar is present and whose original is gone SHALL be reported by `verify`, and importing the same content again SHALL restore the original at its recorded path.

#### Scenario: The original is deleted
- **WHEN** an original is removed, `verify` runs, and the same file is imported again
- **THEN** `verify` reports the missing original, and after the import `verify --full` reports nothing

### Requirement: Every platform passes the same smoke test
CI SHALL run init, import, verify, rebuild, one timeline page and one thumbnail against the built binary on macOS, Linux and Windows, and once more against the release build.

#### Scenario: A Windows-only break
- **WHEN** a change breaks `serve` on Windows only
- **THEN** CI fails on Windows
